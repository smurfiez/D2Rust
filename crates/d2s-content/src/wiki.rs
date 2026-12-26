//! Narrow, dependency-free HTML evidence helpers for the pinned D2 Survivors
//! wiki pages.
//!
//! This is not a general HTML parser. It mirrors the accepted Node
//! `tools/content-import/lib/wiki.mjs` layout rules exactly enough for the
//! four bounded Gate 0 extractors: script/style removal, tag stripping,
//! entity decoding, whitespace normalization, section/table/row/cell
//! extraction and embedded build/commit stamp extraction. Unsupported,
//! missing or ambiguous layouts return explicit errors instead of guessing.

use crate::error::ContentError;
use crate::policy::is_js_whitespace;

fn wiki_error(code: &'static str, detail: impl Into<String>) -> ContentError {
    ContentError::Unsupported {
        code,
        detail: detail.into(),
    }
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn is_tag_boundary(byte: Option<u8>) -> bool {
    match byte {
        None => true,
        Some(value) => !is_word_byte(value),
    }
}

/// Find the next opening tag among `names` starting at byte offset `from`.
/// Returns `(tag_start, name_index, tag_end_after_gt)`.
fn find_named_open(html: &str, names: &[&str], from: usize) -> Option<(usize, usize, usize)> {
    let bytes = html.as_bytes();
    let mut index = from;
    while index < bytes.len() {
        if bytes[index] == b'<' {
            for (name_index, name) in names.iter().enumerate() {
                let name_bytes = name.as_bytes();
                let start = index + 1;
                let end = start + name_bytes.len();
                if end <= bytes.len()
                    && bytes[start..end].eq_ignore_ascii_case(name_bytes)
                    && is_tag_boundary(bytes.get(end).copied())
                {
                    let close = html[end..].find('>')?;
                    return Some((index, name_index, end + close + 1));
                }
            }
        }
        index += 1;
    }
    None
}

fn find_single_named_open(html: &str, name: &str, from: usize) -> Option<(usize, usize)> {
    find_named_open(html, &[name], from).map(|(start, _, end)| (start, end))
}

/// Find an exact closing tag `</name>` matching the Node regex `<\/name>`
/// (no attributes or whitespace between the name and `>`).
fn find_closing_tag(html: &str, name: &str, from: usize) -> Option<(usize, usize)> {
    let bytes = html.as_bytes();
    let name_bytes = name.as_bytes();
    let mut index = from;
    while index + 2 + name_bytes.len() < bytes.len() {
        if bytes[index] == b'<'
            && bytes[index + 1] == b'/'
            && bytes[index + 2..index + 2 + name_bytes.len()].eq_ignore_ascii_case(name_bytes)
            && bytes[index + 2 + name_bytes.len()] == b'>'
        {
            return Some((index, index + 3 + name_bytes.len()));
        }
        index += 1;
    }
    None
}

fn find_any_closing_tag(html: &str, names: &[&str], from: usize) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    for name in names {
        if let Some(found) = find_closing_tag(html, name, from)
            && best.is_none_or(|current| found.0 < current.0)
        {
            best = Some(found);
        }
    }
    best
}

fn tag_has_id(tag: &str, tag_name: &str, wanted_id: &str) -> bool {
    let bytes = tag.as_bytes();
    let pattern = b"id=\"";
    let mut index = 1 + tag_name.len();
    while index + pattern.len() <= bytes.len() {
        if bytes[index..index + pattern.len()].eq_ignore_ascii_case(pattern)
            && (index == 0 || !is_word_byte(bytes[index - 1]))
        {
            let value_start = index + pattern.len();
            if let Some(end_quote) = tag[value_start..].find('"') {
                let value = &tag[value_start..value_start + end_quote];
                if value.eq_ignore_ascii_case(wanted_id) {
                    return true;
                }
            }
        }
        index += 1;
    }
    false
}

fn tag_has_attr(tag: &str, attr: &str) -> bool {
    let bytes = tag.as_bytes();
    let pattern = attr.as_bytes();
    let mut index = 0;
    while index + pattern.len() <= bytes.len() {
        if bytes[index..index + pattern.len()].eq_ignore_ascii_case(pattern)
            && (index == 0 || !is_word_byte(bytes[index - 1]))
        {
            return true;
        }
        index += 1;
    }
    false
}

fn remove_script_style(html: &str) -> String {
    let names = ["script", "style"];
    let mut out = String::with_capacity(html.len());
    let mut position = 0;
    while let Some((start, name_index, tag_end)) = find_named_open(html, &names, position) {
        let name = names[name_index];
        if let Some((_close_start, close_end)) = find_closing_tag(html, name, tag_end) {
            out.push_str(&html[position..start]);
            out.push(' ');
            position = close_end;
        } else {
            // The Node regex requires a matching closing tag; preserve this
            // opening candidate and continue searching from after `<`.
            let next = start + 1;
            out.push_str(&html[position..next]);
            position = next;
        }
    }
    out.push_str(&html[position..]);
    out
}

fn strip_tags(html: &str) -> String {
    let bytes = html.as_bytes();
    let mut out = String::with_capacity(html.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'<'
            && let Some(relative) = html[index + 1..].find('>')
        {
            out.push(' ');
            index = index + 1 + relative + 1;
            continue;
        }
        let ch = html[index..]
            .chars()
            .next()
            .expect("index is a UTF-8 character boundary");
        out.push(ch);
        index += ch.len_utf8();
    }
    decode_entities(&out)
}

fn decode_entity_body(body: &str) -> Option<char> {
    if let Some(hex) = body.strip_prefix("#x") {
        if hex.is_empty() || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let code = u32::from_str_radix(hex, 16).ok()?;
        if code == 0 || code > 0x10_FFFF {
            return None;
        }
        return char::from_u32(code);
    }
    if let Some(decimal) = body.strip_prefix('#') {
        if decimal.is_empty() || !decimal.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let code = decimal.parse::<u32>().ok()?;
        if code == 0 || code > 0x10_FFFF {
            return None;
        }
        return char::from_u32(code);
    }
    if body.is_empty() || !body.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return None;
    }
    match body.to_ascii_lowercase().as_str() {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        _ => None,
    }
}

fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        if let Some(after_amp) = rest.strip_prefix('&')
            && let Some(semicolon) = after_amp.find(';')
        {
            let body = &after_amp[..semicolon];
            if let Some(decoded) = decode_entity_body(body) {
                out.push(decoded);
                index += 1 + semicolon + 1;
                continue;
            }
        }
        let ch = rest
            .chars()
            .next()
            .expect("index is a UTF-8 character boundary");
        out.push(ch);
        index += ch.len_utf8();
    }
    out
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

/// Mirror the Node `normalizeText`: remove executable/style blocks, strip
/// tags, decode entities, collapse whitespace and trim.
pub(crate) fn normalize_text(html: &str) -> String {
    let without_code = remove_script_style(html);
    collapse_js_whitespace(&strip_tags(&without_code))
}

/// Extract the first English (`data-in="en"`) span inside a table cell,
/// falling back to the raw cell HTML like the Node `cellText` helper.
fn cell_text(cell_html: &str) -> String {
    let mut position = 0;
    while let Some((start, tag_end)) = find_single_named_open(cell_html, "span", position) {
        let tag = &cell_html[start..tag_end];
        if tag_has_attr(tag, "data-in=\"en\"")
            && let Some((close_start, _close_end)) = find_closing_tag(cell_html, "span", tag_end)
        {
            return collapse_js_whitespace(&strip_tags(&cell_html[tag_end..close_start]));
        }
        position = tag_end;
    }
    collapse_js_whitespace(&strip_tags(cell_html))
}

/// Find the single `<section id="...">` content block, rejecting missing,
/// incomplete or multiple matching sections.
fn find_section<'a>(html: &'a str, section_id: &str, label: &str) -> Result<&'a str, ContentError> {
    let mut matches = Vec::new();
    let mut position = 0;
    while let Some((start, tag_end)) = find_single_named_open(html, "section", position) {
        let tag = &html[start..tag_end];
        if tag_has_id(tag, "section", section_id) {
            matches.push((start, tag_end));
        }
        position = tag_end;
    }
    if matches.is_empty() {
        return Err(wiki_error(
            "WIKI_SECTION_NOT_FOUND",
            format!("{label}: section #{section_id} was not found; page layout is unsupported"),
        ));
    }
    if matches.len() > 1 {
        return Err(wiki_error(
            "WIKI_SECTION_AMBIGUOUS",
            format!("{label}: duplicate section #{section_id}"),
        ));
    }
    let (_start, tag_end) = matches[0];
    let Some((close_start, _close_end)) = find_closing_tag(html, "section", tag_end) else {
        return Err(wiki_error(
            "WIKI_SECTION_NOT_FOUND",
            format!(
                "{label}: section #{section_id} has no closing tag; page layout is unsupported"
            ),
        ));
    };
    Ok(&html[tag_end..close_start])
}

fn parse_raw_cells(row_html: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut position = 0;
    while let Some((_start, _name_index, tag_end)) =
        find_named_open(row_html, &["td", "th"], position)
    {
        let Some((close_start, close_end)) = find_any_closing_tag(row_html, &["td", "th"], tag_end)
        else {
            position = tag_end;
            continue;
        };
        cells.push(row_html[tag_end..close_start].to_owned());
        position = close_end;
    }
    cells
}

fn parse_raw_rows(table_html: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut position = 0;
    while let Some((_start, tag_end)) = find_single_named_open(table_html, "tr", position) {
        let Some((close_start, close_end)) = find_closing_tag(table_html, "tr", tag_end) else {
            position = tag_end;
            continue;
        };
        let cells = parse_raw_cells(&table_html[tag_end..close_start]);
        if !cells.is_empty() {
            rows.push(cells);
        }
        position = close_end;
    }
    rows
}

fn parse_rows(table_html: &str) -> Vec<Vec<String>> {
    parse_raw_rows(table_html)
        .iter()
        .map(|cells| cells.iter().map(|raw| cell_text(raw)).collect())
        .collect()
}

/// Parse all tables in a wiki section as rows of English cell text.
pub(crate) fn parse_section_tables(
    html: &str,
    section_id: &str,
    label: &str,
) -> Result<Vec<Vec<Vec<String>>>, ContentError> {
    let section = find_section(html, section_id, label)?;
    let mut tables = Vec::new();
    let mut position = 0;
    while let Some((_start, tag_end)) = find_single_named_open(section, "table", position) {
        let Some((close_start, close_end)) = find_closing_tag(section, "table", tag_end) else {
            position = tag_end;
            continue;
        };
        let rows = parse_rows(&section[tag_end..close_start]);
        if !rows.is_empty() {
            tables.push(rows);
        }
        position = close_end;
    }
    if tables.is_empty() {
        return Err(wiki_error(
            "WIKI_TABLE_NOT_FOUND",
            format!("{label}: no tables found in section #{section_id}"),
        ));
    }
    Ok(tables)
}

/// Raw HTML inner content of every table cell in every table of a wiki
/// section. Only the new narrow Sorceress extractors use this; the four
/// Gate 0 extractors keep the exact English-cell `parse_section_tables`
/// behaviour above.
pub(crate) fn parse_section_raw_tables(
    html: &str,
    section_id: &str,
    label: &str,
) -> Result<Vec<Vec<Vec<String>>>, ContentError> {
    let section = find_section(html, section_id, label)?;
    let mut tables = Vec::new();
    let mut position = 0;
    while let Some((_start, tag_end)) = find_single_named_open(section, "table", position) {
        let Some((close_start, close_end)) = find_closing_tag(section, "table", tag_end) else {
            position = tag_end;
            continue;
        };
        let rows = parse_raw_rows(&section[tag_end..close_start]);
        if !rows.is_empty() {
            tables.push(rows);
        }
        position = close_end;
    }
    if tables.is_empty() {
        return Err(wiki_error(
            "WIKI_TABLE_NOT_FOUND",
            format!("{label}: no tables found in section #{section_id}"),
        ));
    }
    Ok(tables)
}

/// Return the raw inner HTML of the single `<section id=...>` block.
pub(crate) fn section_html<'a>(
    html: &'a str,
    section_id: &str,
    label: &str,
) -> Result<&'a str, ContentError> {
    find_section(html, section_id, label)
}

/// Whether the page contains a `<section id=...>` opening tag.
pub(crate) fn section_present(html: &str, section_id: &str) -> bool {
    let mut position = 0;
    while let Some((start, tag_end)) = find_single_named_open(html, "section", position) {
        let tag = &html[start..tag_end];
        if tag_has_id(tag, "section", section_id) {
            return true;
        }
        position = tag_end;
    }
    false
}

/// Raw inner HTML of the single `<article>` block (the page's content,
/// excluding navigation and site footer).
pub(crate) fn article_html<'a>(html: &'a str, label: &str) -> Result<&'a str, ContentError> {
    let mut position = 0;
    let mut found: Option<(usize, usize)> = None;
    while let Some((start, tag_end)) = find_single_named_open(html, "article", position) {
        if found.is_some() {
            return Err(wiki_error(
                "EXTRACTOR_LAYOUT_UNSUPPORTED",
                format!("{label}: multiple article blocks found"),
            ));
        }
        found = Some((start, tag_end));
        position = tag_end;
    }
    let Some((_start, tag_end)) = found else {
        return Err(wiki_error(
            "EXTRACTOR_LAYOUT_UNSUPPORTED",
            format!("{label}: article block was not found"),
        ));
    };
    let Some((close_start, _close_end)) = find_closing_tag(html, "article", tag_end) else {
        return Err(wiki_error(
            "EXTRACTOR_LAYOUT_UNSUPPORTED",
            format!("{label}: article block has no closing tag"),
        ));
    };
    Ok(&html[tag_end..close_start])
}

/// All English (`data-in="en"`) span texts inside a fragment, in document
/// order, using the same tag stripping and whitespace collapsing as
/// `cell_text`/`normalize_text`.
pub(crate) fn english_span_texts(fragment: &str) -> Vec<String> {
    let mut texts = Vec::new();
    let mut position = 0;
    while let Some((start, tag_end)) = find_single_named_open(fragment, "span", position) {
        let tag = &fragment[start..tag_end];
        if tag_has_attr(tag, "data-in=\"en\"")
            && let Some((close_start, close_end)) = find_closing_tag(fragment, "span", tag_end)
        {
            texts.push(collapse_js_whitespace(&strip_tags(
                &fragment[tag_end..close_start],
            )));
            position = close_end;
            continue;
        }
        position = tag_end;
    }
    texts
}

/// Collapsed plain text of an arbitrary HTML fragment (tag stripping plus
/// entity decoding), matching the whitespace rules used by the extractors.
pub(crate) fn collapsed_plain_text(fragment: &str) -> String {
    collapse_js_whitespace(&strip_tags(fragment))
}

/// Every non-overlapping `<tag ...>...</tag>` block in a fragment, returning
/// the raw opening tag and the raw inner HTML. Only valid where `tag` does
/// not nest inside itself (for example `dl`, `dt`, `dd`, `li`, `a`).
pub(crate) fn element_blocks_with_open(fragment: &str, tag: &str) -> Vec<(String, String)> {
    let mut blocks = Vec::new();
    let mut position = 0;
    while let Some((start, tag_end)) = find_single_named_open(fragment, tag, position) {
        let open = fragment[start..tag_end].to_owned();
        let Some((close_start, close_end)) = find_closing_tag(fragment, tag, tag_end) else {
            position = tag_end;
            continue;
        };
        blocks.push((open, fragment[tag_end..close_start].to_owned()));
        position = close_end;
    }
    blocks
}

/// Byte ranges `(tag_start, tag_end)` of every opening `<tag ...>` occurrence.
pub(crate) fn open_tag_ranges(fragment: &str, tag: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut position = 0;
    while let Some((start, tag_end)) = find_single_named_open(fragment, tag, position) {
        ranges.push((start, tag_end));
        position = tag_end;
    }
    ranges
}

/// Inner HTML of an element whose opening tag ends at `tag_end`, plus the
/// end offset after its closing tag. The first closing tag after `tag_end`
/// must belong to this element (no same-tag nesting).
pub(crate) fn element_inner_from<'a>(
    fragment: &'a str,
    tag: &str,
    tag_end: usize,
) -> Option<(&'a str, usize)> {
    let (close_start, close_end) = find_closing_tag(fragment, tag, tag_end)?;
    Some((&fragment[tag_end..close_start], close_end))
}

/// Inner HTML of an element whose opening tag ends at `tag_end`, tracking
/// nested same-name tags so an element such as `div` that contains other
/// `div`s still runs to its own matching closing tag. Returns the inner HTML
/// and the end offset after the matching closing tag, or `None` when the
/// element is not closed. Self-closing forms do not occur in the pinned wiki
/// pages and are treated as openings.
pub(crate) fn nested_element_inner_from<'a>(
    fragment: &'a str,
    tag: &str,
    tag_end: usize,
) -> Option<(&'a str, usize)> {
    let mut depth = 1usize;
    let mut position = tag_end;
    loop {
        let next_open = find_single_named_open(fragment, tag, position);
        let next_close = find_closing_tag(fragment, tag, position);
        match (next_open, next_close) {
            (Some((open_start, open_end)), Some((close_start, close_end))) => {
                if open_start < close_start {
                    depth += 1;
                    position = open_end;
                } else {
                    depth -= 1;
                    if depth == 0 {
                        return Some((&fragment[tag_end..close_start], close_end));
                    }
                    position = close_end;
                }
            }
            (Some((_open_start, open_end)), None) => {
                depth += 1;
                position = open_end;
            }
            (None, Some((close_start, close_end))) => {
                depth -= 1;
                if depth == 0 {
                    return Some((&fragment[tag_end..close_start], close_end));
                }
                position = close_end;
            }
            (None, None) => return None,
        }
    }
}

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

/// Extract the embedded build/commit stamp from a pinned wiki page.
///
/// A missing stamp returns `BuildPin::Missing` (the caller records unverified
/// build metadata). Multiple or conflicting stamps are an explicit ambiguity
/// error, never a last-match fallback.
pub(crate) fn extract_build_pin(html: &str, label: &str) -> Result<BuildPin, ContentError> {
    let text = normalize_text(html);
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
