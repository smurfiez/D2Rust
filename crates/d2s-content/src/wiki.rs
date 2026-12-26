//! HTML evidence helpers for the pinned D2 Survivors wiki pages.
//!
//! Structural parsing is delegated to the maintained HTML5 parser behind
//! `scraper`/`html5ever` (`Html::parse_document`), so malformed markup,
//! attribute quoting/spacing, raw-text (`script`/`style`) closing rules,
//! comment aliases (`--!>`, `<!-->`, `<!--->`, bogus declarations) and list /
//! table auto-closing follow browser HTML5 semantics rather than a hand
//! lexer. On top of that DOM this module keeps only narrow, bounded helpers:
//!
//! - explicit resource bounds (node count and element depth) with typed
//!   `EXTRACTOR_LAYOUT_UNSUPPORTED` failures;
//! - duplicate attribute rejection inside one start tag (HTML5 drops such
//!   duplicates silently; the evidence grammar declares them unsupported);
//! - inert `<template>` rejection for evidence documents and exclusion of
//!   `script`/`style`/`template`/`noscript` content from visible text (the
//!   DOM text model never treats comments or raw code as visible evidence);
//! - complete normalized English views of cells (English `data-in="en"`
//!   spans kept with nested formatting, other-language spans excluded and
//!   recorded, every contributing English span returned);
//! - the legacy Gate 0 `normalize_text`, `parse_section_tables` and
//!   `extract_build_pin` helpers now also derive from DOM text nodes only, so
//!   hidden comments, script/style bodies and templates cannot satisfy
//!   claims or build stamps.
//!
//! This is not a general HTML sanitizer or a security boundary claim: input
//! bytes are still bounded by the existing text/size policy, and the accepted
//! evidence grammar is documented on the Sorceress extractor module.

use scraper::{ElementRef, Html, Node};

use crate::error::ContentError;
use crate::policy::is_js_whitespace;

/// Maximum DOM node depth accepted for evidence documents. The pinned wiki
/// pages are far shallower; deep tag nesting fails explicitly.
pub(crate) const MAX_DOM_DEPTH: usize = 256;
/// Maximum DOM node count accepted for one evidence document after parsing.
pub(crate) const MAX_DOM_NODES: usize = 50_000;

fn wiki_error(code: &'static str, detail: impl Into<String>) -> ContentError {
    ContentError::Unsupported {
        code,
        detail: detail.into(),
    }
}

fn layout_error(label: &str, detail: impl Into<String>) -> ContentError {
    wiki_error(
        "EXTRACTOR_LAYOUT_UNSUPPORTED",
        format!("{label}: {}", detail.into()),
    )
}

/// Collapse JavaScript `\s+` runs to a single space and trim both ends.
fn collapse_js_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    let mut started = false;
    for ch in text.chars() {
        if is_js_whitespace(ch) {
            if started {
                pending_space = true;
            }
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
            started = true;
        }
    }
    out
}

fn skipped_visible_element(name: &str) -> bool {
    matches!(name, "script" | "style" | "template" | "noscript")
}

/// HTML5 raw-text / RCDATA element names whose content is not parsed as
/// markup by browsers. Only used by the linear duplicate-attribute scanner
/// so it skips the same inert bodies as the DOM parser; structural decisions
/// always come from the parsed DOM.
fn raw_text_element(name: &str) -> bool {
    matches!(
        name,
        "script" | "style" | "xmp" | "iframe" | "noembed" | "noframes" | "title" | "textarea"
    )
}

fn find_ascii_ci(bytes: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from >= bytes.len() || needle.len() > bytes.len() - from {
        return None;
    }
    let mut i = from;
    let last = bytes.len() - needle.len();
    while i <= last {
        if bytes[i..i + needle.len()]
            .iter()
            .zip(needle)
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
        {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn find_byte(bytes: &[u8], wanted: u8, from: usize) -> Option<usize> {
    if from >= bytes.len() {
        return None;
    }
    bytes[from..]
        .iter()
        .position(|byte| *byte == wanted)
        .map(|offset| from + offset)
}

/// HTML5 comment start/end handling for the duplicate-attribute scanner:
/// returns the offset after the comment end, or `None` when unterminated.
fn skip_html_comment(bytes: &[u8], after_open: usize) -> Option<usize> {
    let len = bytes.len();
    let mut p = after_open;
    // Abrupt `<!-->` and `<!--->` are empty comments in HTML5.
    if p < len && bytes[p] == b'>' {
        return Some(p + 1);
    }
    if p + 1 < len && bytes[p] == b'-' && bytes[p + 1] == b'>' {
        return Some(p + 2);
    }
    while p < len {
        if bytes[p] == b'-' && p + 1 < len && bytes[p + 1] == b'-' {
            if p + 2 < len && bytes[p + 2] == b'>' {
                return Some(p + 3);
            }
            if p + 3 < len && bytes[p + 2] == b'!' && bytes[p + 3] == b'>' {
                return Some(p + 4);
            }
        }
        p += 1;
    }
    None
}

/// Skip a raw-text/RCDATA element body after its start tag, following the
/// browser end-tag rule (`</name` followed by whitespace, `/` or `>`), then
/// consume through the closing `>`. Returns the offset to continue scanning.
fn skip_raw_text_body(bytes: &[u8], start: usize, tag_name: &str) -> usize {
    let len = bytes.len();
    if tag_name == "plaintext" {
        return len;
    }
    let mut needle = Vec::with_capacity(tag_name.len() + 2);
    needle.extend_from_slice(b"</");
    needle.extend_from_slice(tag_name.as_bytes());
    let mut search_from = start;
    while let Some(offset) = find_ascii_ci(bytes, &needle, search_from) {
        let after_name = offset + needle.len();
        if after_name >= len {
            return len;
        }
        let next = bytes[after_name];
        if next.is_ascii_whitespace() || next == b'/' || next == b'>' {
            return match find_byte(bytes, b'>', after_name) {
                Some(gt) => gt + 1,
                None => len,
            };
        }
        search_from = after_name;
    }
    len
}

/// Linear scan of start tags for duplicate attribute names. HTML5 tokenizers
/// ignore later duplicate attributes; the evidence grammar declares that form
/// unsupported and rejects it explicitly. The scanner mirrors browser skipping
/// of comments, declarations, raw-text/RCDATA bodies and quoted attribute
/// values so it only inspects real start tags, in a single linear pass.
fn check_duplicate_attributes(html: &str, label: &str) -> Result<(), ContentError> {
    let bytes = html.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    while i < len {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"<!--") {
            match skip_html_comment(bytes, i + 4) {
                Some(end) => {
                    i = end;
                    continue;
                }
                None => break,
            }
        }
        if bytes[i..].starts_with(b"<!") || bytes[i..].starts_with(b"<?") {
            match find_byte(bytes, b'>', i + 2) {
                Some(gt) => {
                    i = gt + 1;
                    continue;
                }
                None => break,
            }
        }
        if bytes[i..].starts_with(b"</") {
            match find_byte(bytes, b'>', i + 2) {
                Some(gt) => {
                    i = gt + 1;
                    continue;
                }
                None => break,
            }
        }
        if i + 1 >= len || !bytes[i + 1].is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let name_start = i + 1;
        let mut k = name_start;
        while k < len
            && (bytes[k].is_ascii_alphanumeric() || matches!(bytes[k], b'-' | b':' | b'_' | b'.'))
        {
            k += 1;
        }
        let tag_name = html[name_start..k].to_ascii_lowercase();
        let mut seen_attrs: Vec<String> = Vec::new();
        let mut tag_end = None;
        while k < len {
            while k < len && bytes[k].is_ascii_whitespace() {
                k += 1;
            }
            if k >= len {
                break;
            }
            if bytes[k] == b'>' {
                tag_end = Some(k + 1);
                break;
            }
            if bytes[k] == b'/' {
                k += 1;
                continue;
            }
            let attr_start = k;
            while k < len
                && !bytes[k].is_ascii_whitespace()
                && !matches!(bytes[k], b'=' | b'>' | b'/')
            {
                k += 1;
            }
            if k == attr_start {
                // Stray character in tag syntax; skip it linearly.
                k += 1;
                continue;
            }
            let attr_name = html[attr_start..k].to_ascii_lowercase();
            if seen_attrs.contains(&attr_name) {
                return Err(wiki_error(
                    "EXTRACTOR_LAYOUT_UNSUPPORTED",
                    format!(
                        "{label}: malformed HTML: duplicate attribute {attr_name:?} on <{tag_name}> is unsupported"
                    ),
                ));
            }
            seen_attrs.push(attr_name);
            while k < len && bytes[k].is_ascii_whitespace() {
                k += 1;
            }
            if k < len && bytes[k] == b'=' {
                k += 1;
                while k < len && bytes[k].is_ascii_whitespace() {
                    k += 1;
                }
                if k < len && (bytes[k] == b'"' || bytes[k] == b'\'') {
                    let quote = bytes[k];
                    k += 1;
                    while k < len && bytes[k] != quote {
                        k += 1;
                    }
                    if k < len {
                        k += 1;
                    }
                } else {
                    while k < len && !bytes[k].is_ascii_whitespace() && bytes[k] != b'>' {
                        k += 1;
                    }
                }
            }
        }
        match tag_end {
            Some(end) => i = end,
            None => break,
        }
        if raw_text_element(&tag_name) {
            i = skip_raw_text_body(bytes, i, &tag_name);
        }
    }
    Ok(())
}

fn check_dom_bounds(document: &Html, label: &str) -> Result<(), ContentError> {
    let mut count = 0usize;
    for node in document.tree.nodes() {
        count += 1;
        if count > MAX_DOM_NODES {
            return Err(layout_error(
                label,
                format!("DOM node count exceeds the explicit bound of {MAX_DOM_NODES} nodes"),
            ));
        }
        let depth = node.ancestors().count();
        if depth > MAX_DOM_DEPTH {
            return Err(layout_error(
                label,
                format!("DOM element depth exceeds the explicit bound of {MAX_DOM_DEPTH}"),
            ));
        }
    }
    Ok(())
}

/// Parse a document with the maintained HTML5 parser and enforce the
/// explicit evidence bounds: duplicate attributes, node count, nesting depth
/// and inert `<template>` presence are rejected with typed errors.
pub(crate) fn parse_evidence_document(html: &str, label: &str) -> Result<Html, ContentError> {
    check_duplicate_attributes(html, label)?;
    let document = Html::parse_document(html);
    check_dom_bounds(&document, label)?;
    let has_template = document
        .root_element()
        .descendent_elements()
        .any(|element| element.value().name() == "template");
    if has_template {
        return Err(layout_error(
            label,
            "inert <template> content is unsupported in evidence documents",
        ));
    }
    Ok(document)
}

/// Parse a document without evidence bounds (legacy text/build helpers);
/// still uses the maintained HTML5 parser and never treats comments or
/// script/style/template text as visible content.
fn parse_plain_document(html: &str) -> Html {
    let _ = check_duplicate_attributes(html, "html");
    Html::parse_document(html)
}

/// True when an element has the exact ASCII class token (same token rule as
/// `Element::has_class`, case-sensitive).
pub(crate) fn element_has_class(element: ElementRef<'_>, token: &str) -> bool {
    element
        .attr("class")
        .is_some_and(|value| value.split_whitespace().any(|part| part == token))
}

/// All descendant elements (self included, like `ElementRef::descendent_elements`)
/// with the given lowercase HTML local name.
pub(crate) fn elements_named<'a>(scope: ElementRef<'a>, name: &str) -> Vec<ElementRef<'a>> {
    scope
        .descendent_elements()
        .filter(|element| element.value().name() == name)
        .collect()
}

fn collect_visible_text_children(element: ElementRef<'_>, out: &mut String, depth: usize) {
    if depth > MAX_DOM_DEPTH {
        return;
    }
    for child in element.children() {
        match child.value() {
            Node::Text(text) => {
                out.push_str(text);
                out.push(' ');
            }
            Node::Element(node_element) => {
                let name = node_element.name();
                if skipped_visible_element(name) {
                    out.push(' ');
                } else if let Some(child_element) = ElementRef::wrap(child) {
                    collect_visible_text_children(child_element, out, depth + 1);
                    out.push(' ');
                }
            }
            Node::Comment(_) | Node::Doctype(_) | Node::ProcessingInstruction(_) => {}
            Node::Document | Node::Fragment => {}
        }
    }
}

/// Visible text of an element's subtree with HTML5 parser semantics:
/// comments, `script`/`style` raw text, `template` and `noscript` inert
/// content never contribute; other text nodes are decoded by the parser and
/// whitespace-collapsed.
pub(crate) fn visible_text_of_element(element: ElementRef<'_>) -> String {
    let mut out = String::new();
    collect_visible_text_children(element, &mut out, 0);
    collapse_js_whitespace(&out)
}

/// Document-wide visible text mirroring the previous `normalizeText`: active
/// comment-excluded text only, with whitespace collapsed. Hidden comments can
/// no longer expose their bodies or satisfy build/claim checks.
pub(crate) fn normalize_text(html: &str) -> String {
    let document = parse_plain_document(html);
    let root = document.root_element();
    let mut out = String::new();
    // Include the root element's own text content (not its tag text).
    collect_visible_text_children(root, &mut out, 0);
    collapse_js_whitespace(&out)
}

fn collect_element_text_all(element: ElementRef<'_>, out: &mut String, depth: usize) {
    if depth > MAX_DOM_DEPTH {
        return;
    }
    for child in element.children() {
        match child.value() {
            Node::Text(text) => out.push_str(text),
            Node::Element(node_element) => {
                if let Some(child_element) = ElementRef::wrap(child) {
                    let _ = node_element;
                    collect_element_text_all(child_element, out, depth + 1);
                }
            }
            _ => {}
        }
    }
}

/// Legacy `cellText` behaviour over the DOM: first English (`data-in="en"`)
/// span text, else the whole cell text. Used only by the four Gate 0
/// classification tables; the new Sorceress extractors use complete English
/// views below.
fn legacy_cell_text(cell: ElementRef<'_>) -> String {
    let english = cell.descendent_elements().find(|element| {
        element.value().name() == "span"
            && element
                .attr("data-in")
                .is_some_and(|value| value.eq_ignore_ascii_case("en"))
    });
    let mut out = String::new();
    match english {
        Some(span) => collect_element_text_all(span, &mut out, 0),
        None => collect_element_text_all(cell, &mut out, 0),
    }
    collapse_js_whitespace(&out)
}

/// Parse all tables in a wiki section as rows of English cell text using the
/// HTML5 DOM. Missing or ambiguous sections/tables return the existing Gate 0
/// error codes instead of guessing.
pub(crate) fn parse_section_tables(
    html: &str,
    section_id: &str,
    label: &str,
) -> Result<Vec<Vec<Vec<String>>>, ContentError> {
    let document = parse_evidence_document(html, label)?;
    let root = document.root_element();
    let sections: Vec<ElementRef<'_>> = root
        .descendent_elements()
        .filter(|element| {
            element.value().name() == "section" && element.attr("id") == Some(section_id)
        })
        .collect();
    let section = match sections.len() {
        1 => sections[0],
        0 => {
            return Err(wiki_error(
                "WIKI_SECTION_NOT_FOUND",
                format!("{label}: section #{section_id} was not found; page layout is unsupported"),
            ));
        }
        _ => {
            return Err(wiki_error(
                "WIKI_SECTION_AMBIGUOUS",
                format!("{label}: duplicate section #{section_id}"),
            ));
        }
    };
    let mut tables: Vec<Vec<Vec<String>>> = Vec::new();
    for table in section
        .descendent_elements()
        .filter(|element| element.value().name() == "table")
    {
        let mut rows: Vec<Vec<String>> = Vec::new();
        for row in table
            .descendent_elements()
            .filter(|element| element.value().name() == "tr")
        {
            let cells: Vec<String> = row
                .child_elements()
                .filter(|cell| matches!(cell.value().name(), "td" | "th"))
                .map(legacy_cell_text)
                .collect();
            if !cells.is_empty() {
                rows.push(cells);
            }
        }
        if !rows.is_empty() {
            tables.push(rows);
        }
    }
    if tables.is_empty() {
        return Err(wiki_error(
            "WIKI_TABLE_NOT_FOUND",
            format!("{label}: no tables found in section #{section_id}"),
        ));
    }
    Ok(tables)
}

// ——— Complete normalized English views for new evidence extractors ———

/// Complete normalized English view of one element with every contributing
/// English span in document order and any other-language spans recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EnglishRender {
    pub text: String,
    pub english_spans: Vec<String>,
    pub other_spans: Vec<(String, String)>,
    pub depth_exceeded: bool,
}

fn render_english_children(
    element: ElementRef<'_>,
    out: &mut String,
    english_spans: &mut Vec<String>,
    other_spans: &mut Vec<(String, String)>,
    depth: usize,
    depth_exceeded: &mut bool,
) {
    if depth > MAX_DOM_DEPTH {
        *depth_exceeded = true;
        return;
    }
    for child in element.children() {
        match child.value() {
            Node::Text(text) => out.push_str(text),
            Node::Element(node_element) => {
                let name = node_element.name();
                if skipped_visible_element(name) {
                    continue;
                }
                let Some(child_element) = ElementRef::wrap(child) else {
                    continue;
                };
                if name == "span"
                    && let Some(language) = child_element.attr("data-in")
                {
                    let normalized = language.trim().to_ascii_lowercase();
                    if normalized == "en" {
                        let mut inner = String::new();
                        render_english_children(
                            child_element,
                            &mut inner,
                            english_spans,
                            other_spans,
                            depth + 1,
                            depth_exceeded,
                        );
                        english_spans.push(collapse_js_whitespace(&inner));
                        out.push_str(&inner);
                    } else {
                        let mut all = String::new();
                        collect_element_text_all(child_element, &mut all, depth + 1);
                        other_spans.push((normalized, collapse_js_whitespace(&all)));
                    }
                    continue;
                }
                render_english_children(
                    child_element,
                    out,
                    english_spans,
                    other_spans,
                    depth + 1,
                    depth_exceeded,
                );
            }
            Node::Comment(_) | Node::Doctype(_) | Node::ProcessingInstruction(_) => {}
            Node::Document | Node::Fragment => {}
        }
    }
}

/// Render the complete English view of an element's subtree. Other-language
/// spans (`data-in` other than `en`) are excluded from the visible English
/// text and recorded; comments and script/style/template content never
/// contribute; English nested formatting spans keep their text.
pub(crate) fn render_english(element: ElementRef<'_>) -> EnglishRender {
    let mut out = String::new();
    let mut english_spans = Vec::new();
    let mut other_spans = Vec::new();
    let mut depth_exceeded = false;
    render_english_children(
        element,
        &mut out,
        &mut english_spans,
        &mut other_spans,
        0,
        &mut depth_exceeded,
    );
    EnglishRender {
        text: collapse_js_whitespace(&out),
        english_spans,
        other_spans,
        depth_exceeded,
    }
}

// ——— Embedded build/commit stamp extraction ———

/// Embedded build/commit stamp extraction result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BuildPin {
    Missing,
    Found { build: String, commit: String },
}

fn skip_js_whitespace(text: &str, mut index: usize) -> usize {
    while index < text.len() {
        let ch = text[index..]
            .chars()
            .next()
            .expect("index is a UTF-8 character boundary");
        if is_js_whitespace(ch) {
            index += ch.len_utf8();
        } else {
            break;
        }
    }
    index
}

/// Match a single build stamp attempt starting at `start`.
/// Returns `(build, commit, end_index)`.
fn match_stamp_at(text: &str, start: usize) -> Option<(String, String, usize)> {
    let bytes = text.as_bytes();
    let date_end = start.checked_add(8)?;
    if date_end >= bytes.len() || !bytes[start..date_end].iter().all(u8::is_ascii_digit) {
        return None;
    }
    if bytes[date_end] != b'.' {
        return None;
    }
    let mut patch_end = date_end + 1;
    while patch_end < bytes.len() && bytes[patch_end].is_ascii_digit() {
        patch_end += 1;
    }
    if patch_end == date_end + 1 {
        return None;
    }
    let build = text[start..patch_end].to_owned();
    let after_build = skip_js_whitespace(text, patch_end);
    if !text[after_build..].starts_with('·') {
        return None;
    }
    let after_middle_dot = skip_js_whitespace(text, after_build + '·'.len_utf8());
    let mut commit_end = after_middle_dot;
    let mut hex_count = 0usize;
    while commit_end < bytes.len() && hex_count < 40 {
        let byte = bytes[commit_end];
        if byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte) {
            commit_end += 1;
            hex_count += 1;
        } else {
            break;
        }
    }
    if hex_count < 7 {
        return None;
    }
    let commit = text[after_middle_dot..commit_end].to_owned();
    Some((build, commit, commit_end))
}

/// Extract the embedded build/commit stamp from the active visible text of a
/// pinned wiki page (comments, script/style and template text are excluded by
/// the DOM text model). Multiple or conflicting visible stamps are an
/// explicit ambiguity error, never a last-match fallback.
pub(crate) fn extract_build_pin(html: &str, label: &str) -> Result<BuildPin, ContentError> {
    let document = parse_evidence_document(html, label)?;
    let text = visible_text_of_element(document.root_element());
    let mut matches = Vec::new();
    let mut next_allowed = 0usize;
    for (index, _) in text.char_indices() {
        if index < next_allowed {
            continue;
        }
        if !text.as_bytes()[index].is_ascii_digit() {
            continue;
        }
        if let Some((build, commit, end)) = match_stamp_at(&text, index) {
            matches.push((build, commit));
            next_allowed = end;
        }
    }
    if matches.is_empty() {
        return Ok(BuildPin::Missing);
    }
    let first = &matches[0];
    if matches.len() > 1 {
        return Err(wiki_error(
            "WIKI_BUILD_PIN_AMBIGUOUS",
            format!(
                "{label}: multiple build stamps found: {}",
                matches
                    .iter()
                    .map(|(build, commit)| format!("{build}|{commit}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ));
    }
    Ok(BuildPin::Found {
        build: first.0.clone(),
        commit: first.1.clone(),
    })
}
