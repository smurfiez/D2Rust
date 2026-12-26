//! HTML evidence helpers for the pinned D2 Survivors wiki pages.
//!
//! Structural parsing is delegated to the maintained HTML5 tokenizer and tree
//! builder (`html5ever = 0.40.1` directly for the duplicate-attribute token
//! stream, `scraper = 0.29.0` for the DOM tree), so malformed markup,
//! attribute quoting/spacing, raw-text/RCDATA closing rules, comment aliases
//! (`--!>`, `<!-->`, `<!--->`, bogus declarations), list/table auto-closing,
//! foreign content/SVG integration points and `<noscript>` scripting-mode
//! behavior all follow browser HTML5 semantics rather than a hand lexer.
//! On top of that DOM this module keeps only narrow, bounded helpers:
//!
//! - explicit resource bounds (node count and element depth) with typed
//!   `EXTRACTOR_LAYOUT_UNSUPPORTED` failures;
//! - duplicate attribute rejection from the real html5ever token stream
//!   (`Tag.had_duplicate_attributes`), browser-faithful across foreign
//!   content/SVG integration points, `<noscript>`, RCDATA/raw-text and
//!   self-closing rules (HTML5 would drop duplicates silently; the evidence
//!   grammar declares them unsupported);
//! - inert `<template>` rejection for evidence documents and exclusion of
//!   `script`/`style`/`template`/`noscript`/`title`/`textarea`/`iframe`/
//!   `xmp`/`noembed`/`noframes` content from visible text (the DOM text
//!   model never treats comments or non-visible raw text as evidence);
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

use std::cell::RefCell;
use std::rc::Rc;

use html5ever::TokenizerResult;
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::{
    BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};
use html5ever::tree_builder::{TreeBuilder, TreeBuilderOpts};
use scraper::{ElementRef, Html, HtmlTreeSink, Node};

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
    // Elements whose DOM text is never visible document content: executable
    // raw text, inert/template content, and raw-text/RCDATA body elements
    // (`title`, `textarea`, `iframe`, `xmp`, `noembed`, `noframes`). Comments
    // are excluded separately by the DOM node model.
    matches!(
        name,
        "script"
            | "style"
            | "template"
            | "noscript"
            | "title"
            | "textarea"
            | "iframe"
            | "xmp"
            | "noembed"
            | "noframes"
    )
}

/// Visibility predicate for evidence lookups: the element itself and every
/// ancestor up to the bounded DOM depth must be non-skipped visible document
/// content. A node nested inside `<title>`/`<textarea>`/`<iframe>`/`<xmp>`/
/// `<noembed>`/`<noframes>` (including HTML integration points inside SVG),
/// `<script>`, `<style>`, `<template>` or `<noscript>` is never evidence even
/// if an anchor selector starts directly at or below it. The ancestor walk is
/// bounded by [`MAX_DOM_DEPTH`]; a deeper chain is not visible evidence.
pub(crate) fn element_is_visible_evidence(element: ElementRef<'_>) -> bool {
    if skipped_visible_element(element.value().name()) {
        return false;
    }
    let mut depth = 0usize;
    for ancestor in element.ancestors() {
        depth += 1;
        if depth > MAX_DOM_DEPTH {
            return false;
        }
        if let Some(ancestor_element) = ElementRef::wrap(ancestor)
            && skipped_visible_element(ancestor_element.value().name())
        {
            return false;
        }
    }
    true
}

/// One duplicate-attribute occurrence observed on a real tokenizer tag
/// token. The HTML5 tokenizer keeps the first attribute and drops later
/// duplicates silently, exposing only the boolean flag plus the retained
/// attributes, so the report preserves element name, start/end kind and the
/// retained attribute labels.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DuplicateAttributeOccurrence {
    tag: String,
    closing: bool,
    attributes: Vec<String>,
}

/// Token sink wrapper around the real html5ever tree builder: forwards every
/// token unchanged (including raw-text/plaintext state requests) and records
/// `Tag.had_duplicate_attributes` from the actual browser token stream.
struct DuplicateRecordingSink<S> {
    inner: S,
    duplicates: Rc<RefCell<Vec<DuplicateAttributeOccurrence>>>,
}

impl<S: TokenSink> TokenSink for DuplicateRecordingSink<S> {
    type Handle = S::Handle;

    fn process_token(&self, token: Token, line_number: u64) -> TokenSinkResult<Self::Handle> {
        if let Token::TagToken(tag) = &token
            && tag.had_duplicate_attributes
        {
            let attributes = tag
                .attrs
                .iter()
                .map(|attr| attr.name.local.to_string())
                .collect();
            self.duplicates
                .borrow_mut()
                .push(DuplicateAttributeOccurrence {
                    tag: tag.name.to_string(),
                    closing: tag.kind == TagKind::EndTag,
                    attributes,
                });
        }
        self.inner.process_token(token, line_number)
    }

    fn end(&self) {
        self.inner.end();
    }

    fn adjusted_current_node_present_but_not_in_html_namespace(&self) -> bool {
        self.inner
            .adjusted_current_node_present_but_not_in_html_namespace()
    }
}

/// Parse one HTML document with the maintained HTML5 tokenizer and tree
/// builder in a single pass, recording every tag token whose attributes had a
/// duplicate. The tokenizer drives the real tree builder with its own
/// browser-faithful state machine (raw text, RCDATA, foreign content/SVG
/// integration points, `<noscript>` scripting mode, self-closing flags and
/// comment/declaration recovery), so no separate lexical scanner is needed.
fn parse_html_recording_duplicates(html: &str) -> (Html, Vec<DuplicateAttributeOccurrence>) {
    let duplicates: Rc<RefCell<Vec<DuplicateAttributeOccurrence>>> =
        Rc::new(RefCell::new(Vec::new()));
    let tree_builder = TreeBuilder::new(
        HtmlTreeSink::new(Html::new_document()),
        TreeBuilderOpts::default(),
    );
    let sink = DuplicateRecordingSink {
        inner: tree_builder,
        duplicates: Rc::clone(&duplicates),
    };
    let tokenizer = Tokenizer::new(sink, TokenizerOpts::default());
    let input_buffer = BufferQueue::default();
    input_buffer.push_back(StrTendril::from(html));
    loop {
        if matches!(tokenizer.feed(&input_buffer), TokenizerResult::Done) {
            break;
        }
    }
    tokenizer.end();
    let recording_sink = tokenizer.sink;
    let tree_builder = recording_sink.inner;
    let document = tree_builder.sink.0.into_inner();
    let occurrences = duplicates.borrow().clone();
    (document, occurrences)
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

/// Parse a document with the maintained HTML5 tokenizer/tree builder and
/// enforce the explicit evidence bounds: duplicate attributes from the real
/// token stream, node count, nesting depth and inert `<template>` presence
/// are rejected with typed errors carrying the caller label.
pub(crate) fn parse_evidence_document(html: &str, label: &str) -> Result<Html, ContentError> {
    let (document, duplicates) = parse_html_recording_duplicates(html);
    if let Some(first) = duplicates.first() {
        let tag_display = if first.closing {
            format!("</{}>", first.tag)
        } else {
            format!("<{}>", first.tag)
        };
        let attributes = if first.attributes.is_empty() {
            "none retained".to_owned()
        } else {
            first
                .attributes
                .iter()
                .map(|name| format!("{name:?}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        return Err(layout_error(
            label,
            format!(
                "malformed HTML: duplicate attribute on {tag_display} (attributes: [{attributes}]) is unsupported"
            ),
        ));
    }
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

/// True when an element has the exact ASCII class token (same token rule as
/// `Element::has_class`, case-sensitive).
pub(crate) fn element_has_class(element: ElementRef<'_>, token: &str) -> bool {
    element
        .attr("class")
        .is_some_and(|value| value.split_whitespace().any(|part| part == token))
}

/// All visible descendant elements (self included, like
/// `ElementRef::descendent_elements`) with the given lowercase HTML local
/// name. Elements hidden by `skipped_visible_element` self/ancestor are
/// excluded, and a hidden scope yields no matches.
pub(crate) fn elements_named<'a>(scope: ElementRef<'a>, name: &str) -> Vec<ElementRef<'a>> {
    if !element_is_visible_evidence(scope) {
        return Vec::new();
    }
    scope
        .descendent_elements()
        .filter(|element| element.value().name() == name && element_is_visible_evidence(*element))
        .collect()
}

fn collect_visible_text_children(element: ElementRef<'_>, out: &mut String, depth: usize) {
    if depth > MAX_DOM_DEPTH || !element_is_visible_evidence(element) {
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
/// no longer expose their bodies or satisfy build/claim checks. Uses the same
/// bounded evidence-document parse as structural extraction (duplicate
/// attributes, node count, depth and inert template are typed errors).
pub(crate) fn normalize_text(html: &str, label: &str) -> Result<String, ContentError> {
    let document = parse_evidence_document(html, label)?;
    let root = document.root_element();
    let mut out = String::new();
    // Include the root element's own text content (not its tag text).
    collect_visible_text_children(root, &mut out, 0);
    Ok(collapse_js_whitespace(&out))
}

fn collect_element_text_all(element: ElementRef<'_>, out: &mut String, depth: usize) {
    if depth > MAX_DOM_DEPTH || !element_is_visible_evidence(element) {
        return;
    }
    for child in element.children() {
        match child.value() {
            Node::Text(text) => out.push_str(text),
            Node::Element(_) => {
                if let Some(child_element) = ElementRef::wrap(child) {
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
    if !element_is_visible_evidence(cell) {
        return String::new();
    }
    let english = cell.descendent_elements().find(|element| {
        element.value().name() == "span"
            && element_is_visible_evidence(*element)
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
    let sections: Vec<ElementRef<'_>> = elements_named(root, "section")
        .into_iter()
        .filter(|element| element.attr("id") == Some(section_id))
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
    for table in elements_named(section, "table") {
        let mut rows: Vec<Vec<String>> = Vec::new();
        for row in elements_named(table, "tr") {
            let cells: Vec<String> = row
                .child_elements()
                .filter(|cell| {
                    matches!(cell.value().name(), "td" | "th") && element_is_visible_evidence(*cell)
                })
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
    pub visible: bool,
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
    if !element_is_visible_evidence(element) {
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
                if !element_is_visible_evidence(child_element) {
                    continue;
                }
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
    let visible = element_is_visible_evidence(element);
    if !visible {
        return EnglishRender {
            text: String::new(),
            english_spans: Vec::new(),
            other_spans: Vec::new(),
            depth_exceeded: false,
            visible: false,
        };
    }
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
        visible,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_text_propagates_duplicate_attribute_errors_and_excludes_hidden_content() {
        let error = normalize_text("<p class=\"a\" class=\"b\">x</p>", "unit.html").unwrap_err();
        assert_eq!(error.code(), "EXTRACTOR_LAYOUT_UNSUPPORTED");
        let message = error.to_string();
        assert!(message.contains("unit.html"), "{message}");
        assert!(
            message.contains("duplicate attribute on <p> (attributes: [\"class\"])"),
            "{message}"
        );

        let visible = normalize_text(
            "<p>A<!-- hidden -->B<script>script</script><style>style</style><title>title</title><textarea>ta</textarea><iframe>fr</iframe><xmp>x</xmp><noembed>ne</noembed><noframes>nf</noframes><noscript>ns</noscript>C</p>",
            "unit.html",
        )
        .unwrap();
        assert_eq!(visible, "A B C");
        for hidden in [
            "hidden", "script", "style", "title", "ta", "fr", "x", "ne", "nf", "ns",
        ] {
            assert!(!visible.split_whitespace().any(|word| word == hidden));
        }
    }

    #[test]
    fn visibility_predicate_checks_self_and_every_ancestor_for_all_evidence_lookups() {
        // SVG `<title>` is an HTML integration point: the `<section>`/`<span>`
        // inside it are active DOM nodes whose ancestor is hidden, so anchor
        // selectors, cell rendering and legacy cell text must all exclude them.
        let html = "<html><body><svg><title><section id=\"hidden\"><dl class=\"wiki-facts\"><div><dt>A</dt><dd><span data-in=\"en\">10</span></dd></div></dl></section></title></svg><section id=\"visible\"><dl class=\"wiki-facts\"><div><dt>B</dt><dd><span data-in=\"en\">20</span></dd></div></dl></section></body></html>";
        let document = parse_evidence_document(html, "unit.html").unwrap();
        let root = document.root_element();
        assert!(element_is_visible_evidence(root));

        // Anchor queries from the document root never see the hidden section
        // or the hidden facts list; the visible one is found exactly once.
        let hidden_sections: Vec<_> = elements_named(root, "section")
            .into_iter()
            .filter(|element| element.attr("id") == Some("hidden"))
            .collect();
        assert!(hidden_sections.is_empty());
        let visible_sections: Vec<_> = elements_named(root, "section")
            .into_iter()
            .filter(|element| element.attr("id") == Some("visible"))
            .collect();
        assert_eq!(visible_sections.len(), 1);
        assert_eq!(elements_named(root, "dl").len(), 1);

        // Even if a caller already holds a descendant inside the hidden
        // subtree, the predicate rejects it (self/ancestor walk), and every
        // text/English/legacy helper yields nothing for it.
        let hidden_section = root
            .descendent_elements()
            .find(|element| element.value().name() == "section")
            .unwrap();
        assert_eq!(hidden_section.attr("id"), Some("hidden"));
        assert!(!element_is_visible_evidence(hidden_section));
        let hidden_span = hidden_section
            .descendent_elements()
            .find(|element| element.value().name() == "span")
            .unwrap();
        assert!(!element_is_visible_evidence(hidden_span));
        assert!(elements_named(hidden_section, "dl").is_empty());
        assert!(elements_named(hidden_span, "span").is_empty());
        let rendered = render_english(hidden_span);
        assert!(!rendered.visible);
        assert!(rendered.text.is_empty());
        assert!(rendered.english_spans.is_empty());
        assert!(visible_text_of_element(hidden_section).is_empty());
        assert!(legacy_cell_text(hidden_section).is_empty());
        assert!(legacy_cell_text(hidden_span).is_empty());

        // The visible sibling still renders and is visible evidence.
        let visible_dd = visible_sections[0]
            .descendent_elements()
            .find(|element| element.value().name() == "dd")
            .unwrap();
        assert!(element_is_visible_evidence(visible_dd));
        assert_eq!(render_english(visible_dd).text, "20");
        assert_eq!(legacy_cell_text(visible_dd), "20");

        // Table cells starting at a hidden descendant (legacy class tables)
        // are empty and never look up an English span inside them.
        let table_html = "<table><tr><td><svg><title><span data-in=\"en\">30</span></title></svg></td><td><span data-in=\"en\">40</span></td></tr></table>";
        let table_document = parse_evidence_document(table_html, "unit.html").unwrap();
        let table_root = table_document.root_element();
        let cells: Vec<_> = table_root
            .descendent_elements()
            .filter(|element| element.value().name() == "td")
            .collect();
        assert_eq!(cells.len(), 2);
        assert!(legacy_cell_text(cells[0]).is_empty());
        assert_eq!(legacy_cell_text(cells[1]), "40");
        let hidden_english_span = cells[0]
            .descendent_elements()
            .find(|element| element.value().name() == "span")
            .unwrap();
        assert!(!element_is_visible_evidence(hidden_english_span));
        assert!(legacy_cell_text(hidden_english_span).is_empty());

        // `parse_section_tables` uses the same visible section lookup: a
        // hidden section is missing, not selected.
        let hidden_section_html = "<html><body><svg><title><section id=\"classes\"><table><tr><td><span data-in=\"en\">30</span></td></tr></table></section></title></svg></body></html>";
        let error = parse_section_tables(hidden_section_html, "classes", "unit.html").unwrap_err();
        assert_eq!(error.code(), "WIKI_SECTION_NOT_FOUND");

        // Other raw-text/RCDATA ancestors behave the same as SVG title.
        for tag in [
            "textarea", "iframe", "xmp", "noembed", "noframes", "script", "style",
        ] {
            let html = format!(
                "<div><{tag}><section id=\"classes\"><table><tr><td>1</td></tr></table></section></{tag}></div>"
            );
            let document = parse_evidence_document(&html, "unit.html").unwrap();
            let root = document.root_element();
            assert!(elements_named(root, "section").is_empty(), "{tag}");
            assert!(elements_named(root, "table").is_empty(), "{tag}");
        }
    }

    #[test]
    fn extract_build_pin_ignores_stamps_only_in_non_visible_or_comment_content() {
        for tag in [
            "title", "textarea", "iframe", "xmp", "noembed", "noframes", "script", "style",
        ] {
            let html = format!("<p>Visible text</p><{tag}>20261224.1 ·b9cdbd537</{tag}>");
            assert!(
                matches!(
                    extract_build_pin(&html, "unit.html").unwrap(),
                    BuildPin::Missing
                ),
                "{tag} must not establish a build stamp"
            );
        }
        let comment = "<p>Visible text</p><!-- 20261224.1 ·b9cdbd537 -->";
        assert!(matches!(
            extract_build_pin(comment, "unit.html").unwrap(),
            BuildPin::Missing
        ));
        let visible = "<p>From build 20261224.1 ·b9cdbd537.</p>";
        assert!(matches!(
            extract_build_pin(visible, "unit.html").unwrap(),
            BuildPin::Found { build, commit } if build == "20261224.1" && commit == "b9cdbd537"
        ));
    }
}
