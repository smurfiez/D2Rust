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

// ---------------------------------------------------------------------------
// Bounded structural HTML tree for the narrow new Sorceress extractors.
//
// The accepted grammar is the strictly well-nested, comment-ignoring markup
// of the pinned wiki pages: elements open and close in matching order, raw
// text elements (`script`/`style`) are opaque and skipped, standard HTML void
// elements and explicit `/>` elements are empty, comments `<!-- ... -->` and
// declarations `<!...>` are ignored (never trusted as markup or text), and
// attribute values may contain `>` inside single or double quotes. Anything
// else (unterminated comment/tag/quote, mismatched or unclosed tags, nested
// same-name structural headings where callers require exactly one) is an
// explicit unsupported-layout error. This is not a browser HTML parser and
// makes no general HTML-security claim; it is a bounded lexical tree for the
// pinned wiki evidence and its negative probes.
// ---------------------------------------------------------------------------

/// One parsed HTML node: either an element or a raw text segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HtmlNode<'a> {
    tag: String,
    open_tag: &'a str,
    inner: &'a str,
    text: &'a str,
    children: Vec<HtmlNode<'a>>,
}

impl<'a> HtmlNode<'a> {
    pub(crate) fn tag_name(&self) -> &str {
        &self.tag
    }

    pub(crate) fn is_text(&self) -> bool {
        self.tag == "#text"
    }

    pub(crate) fn is_element(&self, name: &str) -> bool {
        self.tag == name
    }

    pub(crate) fn attr(&self, name: &str) -> Option<String> {
        if self.is_text() || self.tag == "#root" {
            return None;
        }
        tag_attr_value(self.open_tag, name)
    }

    pub(crate) fn has_class(&self, token: &str) -> bool {
        self.attr("class")
            .is_some_and(|value| value.split_whitespace().any(|part| part == token))
    }

    pub(crate) fn inner_html(&self) -> &'a str {
        self.inner
    }

    pub(crate) fn text(&self) -> &'a str {
        self.text
    }

    pub(crate) fn children(&self) -> &[HtmlNode<'a>] {
        &self.children
    }

    /// Direct element children in document order (text nodes excluded).
    pub(crate) fn child_elements(&self) -> Vec<&HtmlNode<'a>> {
        self.children
            .iter()
            .filter(|child| !child.is_text())
            .collect()
    }

    fn collect_descendants<'b>(&'b self, name: &str, out: &mut Vec<&'b HtmlNode<'a>>) {
        for child in &self.children {
            if child.is_element(name) {
                out.push(child);
            }
            child.collect_descendants(name, out);
        }
    }

    /// All descendant elements with the given lowercase tag name, in
    /// document order (self excluded).
    pub(crate) fn descendants_named<'b>(&'b self, name: &str) -> Vec<&'b HtmlNode<'a>> {
        let mut out = Vec::new();
        self.collect_descendants(name, &mut out);
        out
    }
}

fn html_parse_error(label: &str, detail: impl Into<String>) -> ContentError {
    ContentError::Unsupported {
        code: "EXTRACTOR_LAYOUT_UNSUPPORTED",
        detail: format!("{label}: malformed HTML: {}", detail.into()),
    }
}

fn find_ascii_case_insensitive(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    let needle_lower = needle.to_ascii_lowercase();
    let haystack_lower = haystack.to_ascii_lowercase();
    if from > haystack_lower.len() {
        return None;
    }
    haystack_lower[from..]
        .find(&needle_lower)
        .map(|offset| from + offset)
}

fn is_void_element(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

fn is_tag_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b':' | b'_' | b'.')
}

struct ParseFrame<'a> {
    name: String,
    open_start: usize,
    open_end: usize,
    children: Vec<HtmlNode<'a>>,
}

fn flush_text<'a>(stack: &mut [ParseFrame<'a>], fragment: &'a str, start: usize, end: usize) {
    if end > start
        && let Some(top) = stack.last_mut()
    {
        top.children.push(HtmlNode {
            tag: "#text".to_owned(),
            open_tag: "",
            inner: "",
            text: &fragment[start..end],
            children: Vec::new(),
        });
    }
}

/// Parse one HTML fragment into a strictly balanced, comment-ignoring tree.
/// See the block comment above for the accepted grammar.
pub(crate) fn parse_html_tree<'a>(
    fragment: &'a str,
    label: &str,
) -> Result<HtmlNode<'a>, ContentError> {
    const MAX_DEPTH: usize = 256;
    let bytes = fragment.as_bytes();
    let len = bytes.len();
    let mut stack: Vec<ParseFrame<'a>> = vec![ParseFrame {
        name: "#root".to_owned(),
        open_start: 0,
        open_end: 0,
        children: Vec::new(),
    }];
    let mut i = 0usize;
    let mut text_start = 0usize;
    while i < len {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let lt = i;
        // Comment: ignored like the HTML DOM, never trusted as markup/text.
        if fragment[lt..].starts_with("<!--") {
            let Some(close) = fragment[lt + 4..].find("-->") else {
                return Err(html_parse_error(label, "unterminated HTML comment"));
            };
            flush_text(&mut stack, fragment, text_start, lt);
            i = lt + 4 + close + 3;
            text_start = i;
            continue;
        }
        // Declaration/doctype or processing instruction: ignored.
        if fragment[lt..].starts_with("<!") || fragment[lt..].starts_with("<?") {
            let mut k = lt + 2;
            let mut quote: Option<u8> = None;
            let mut found = None;
            while k < len {
                let c = bytes[k];
                if let Some(q) = quote {
                    if c == q {
                        quote = None;
                    }
                } else if c == b'"' || c == b'\'' {
                    quote = Some(c);
                } else if c == b'>' {
                    found = Some(k + 1);
                    break;
                }
                k += 1;
            }
            let Some(end) = found else {
                return Err(html_parse_error(
                    label,
                    "unterminated HTML declaration/processing instruction",
                ));
            };
            flush_text(&mut stack, fragment, text_start, lt);
            i = end;
            text_start = i;
            continue;
        }
        // Closing tag.
        if fragment[lt..].starts_with("</") {
            let mut k = lt + 2;
            let name_start = k;
            while k < len && is_tag_name_byte(bytes[k]) {
                k += 1;
            }
            if k == name_start || !bytes[name_start].is_ascii_alphabetic() {
                return Err(html_parse_error(
                    label,
                    format!("malformed closing tag at byte {lt}"),
                ));
            }
            let name = fragment[name_start..k].to_ascii_lowercase();
            while k < len && bytes[k].is_ascii_whitespace() {
                k += 1;
            }
            if k >= len || bytes[k] != b'>' {
                return Err(html_parse_error(
                    label,
                    format!("malformed closing tag </{name}> at byte {lt}"),
                ));
            }
            let close_end = k + 1;
            flush_text(&mut stack, fragment, text_start, lt);
            if stack.len() <= 1 {
                return Err(html_parse_error(
                    label,
                    format!("unexpected closing tag </{name}> at byte {lt}"),
                ));
            }
            let frame = stack.pop().expect("stack length checked above");
            if frame.name != name {
                return Err(html_parse_error(
                    label,
                    format!(
                        "mismatched closing tag </{name}> at byte {lt} closes <{}> opened at byte {}",
                        frame.name, frame.open_start
                    ),
                ));
            }
            let node = HtmlNode {
                tag: frame.name,
                open_tag: &fragment[frame.open_start..frame.open_end],
                inner: &fragment[frame.open_end..lt],
                text: "",
                children: frame.children,
            };
            stack
                .last_mut()
                .expect("root frame always present")
                .children
                .push(node);
            i = close_end;
            text_start = i;
            continue;
        }
        // Opening tag: `<` immediately followed by an ASCII letter.
        if lt + 1 < len && bytes[lt + 1].is_ascii_alphabetic() {
            let mut k = lt + 1;
            while k < len && is_tag_name_byte(bytes[k]) {
                k += 1;
            }
            let name = fragment[lt + 1..k].to_ascii_lowercase();
            let mut quote: Option<u8> = None;
            let mut found = None;
            while k < len {
                let c = bytes[k];
                if let Some(q) = quote {
                    if c == q {
                        quote = None;
                    }
                } else if c == b'"' || c == b'\'' {
                    quote = Some(c);
                } else if c == b'<' {
                    return Err(html_parse_error(
                        label,
                        format!("unexpected '<' inside opening tag <{name}> at byte {lt}"),
                    ));
                } else if c == b'>' {
                    found = Some(k + 1);
                    break;
                }
                k += 1;
            }
            let Some(tag_end) = found else {
                return Err(html_parse_error(
                    label,
                    format!("unterminated opening tag <{name}> at byte {lt}"),
                ));
            };
            let raw = &fragment[lt..tag_end];
            let trimmed = raw[..raw.len() - 1].trim_end();
            let self_closing = trimmed.ends_with('/');
            flush_text(&mut stack, fragment, text_start, lt);
            // Raw text elements: skip their whole body as opaque text.
            if !self_closing && (name == "script" || name == "style") {
                let close_needle = format!("</{name}");
                let mut search_from = tag_end;
                let mut found_close = None;
                while let Some(offset) =
                    find_ascii_case_insensitive(fragment, &close_needle, search_from)
                {
                    let after_name = offset + close_needle.len();
                    let next = bytes.get(after_name).copied();
                    let boundary = next.is_none_or(|byte| !is_tag_name_byte(byte));
                    if !boundary {
                        search_from = after_name;
                        continue;
                    }
                    let mut p = after_name;
                    while p < len && bytes[p].is_ascii_whitespace() {
                        p += 1;
                    }
                    if p < len && bytes[p] == b'>' {
                        found_close = Some(p + 1);
                        break;
                    }
                    search_from = after_name;
                }
                let Some(close_end) = found_close else {
                    return Err(html_parse_error(
                        label,
                        format!("unterminated raw text element <{name}> at byte {lt}"),
                    ));
                };
                i = close_end;
                text_start = i;
                continue;
            }
            if is_void_element(&name) || self_closing {
                stack
                    .last_mut()
                    .expect("root frame always present")
                    .children
                    .push(HtmlNode {
                        tag: name,
                        open_tag: raw,
                        inner: "",
                        text: "",
                        children: Vec::new(),
                    });
            } else {
                if stack.len() >= MAX_DEPTH {
                    return Err(html_parse_error(
                        label,
                        format!("element nesting depth exceeds {MAX_DEPTH} at byte {lt}"),
                    ));
                }
                stack.push(ParseFrame {
                    name,
                    open_start: lt,
                    open_end: tag_end,
                    children: Vec::new(),
                });
            }
            i = tag_end;
            text_start = i;
            continue;
        }
        // A literal `<` that does not start a tag/comment/declaration is text.
        i += 1;
    }
    flush_text(&mut stack, fragment, text_start, len);
    if stack.len() != 1 {
        let top = stack.last().expect("root frame always present");
        return Err(html_parse_error(
            label,
            format!(
                "unclosed element <{}> opened at byte {}",
                top.name, top.open_start
            ),
        ));
    }
    let root = stack.pop().expect("root frame always present");
    Ok(HtmlNode {
        tag: root.name,
        open_tag: "",
        inner: fragment,
        text: "",
        children: root.children,
    })
}

/// Value of an attribute on an opening tag string, case-insensitive name
/// match with a token boundary before the attribute name.
pub(crate) fn tag_attr_value(open_tag: &str, attr: &str) -> Option<String> {
    let lower = open_tag.to_ascii_lowercase();
    let pattern = format!("{}=\"", attr.to_ascii_lowercase());
    let mut search_from = 0;
    while let Some(offset) = lower[search_from..].find(&pattern) {
        let index = search_from + offset;
        let boundary_ok = index == 0
            || (!open_tag.as_bytes()[index - 1].is_ascii_alphanumeric()
                && open_tag.as_bytes()[index - 1] != b'_'
                && open_tag.as_bytes()[index - 1] != b'-');
        if boundary_ok {
            let start = index + pattern.len();
            let end = open_tag[start..].find('"')?;
            return Some(open_tag[start..start + end].to_owned());
        }
        search_from = index + 1;
    }
    None
}

/// The single `<article>` subtree of a page, excluding navigation and site
/// footer. Missing or multiple article blocks are explicit errors.
pub(crate) fn article_node<'a, 'b>(
    root: &'b HtmlNode<'a>,
    label: &str,
) -> Result<&'b HtmlNode<'a>, ContentError> {
    let mut articles = root.descendants_named("article");
    match articles.len() {
        1 => Ok(articles.remove(0)),
        0 => Err(ContentError::Unsupported {
            code: "EXTRACTOR_LAYOUT_UNSUPPORTED",
            detail: format!("{label}: article block was not found"),
        }),
        count => Err(ContentError::Unsupported {
            code: "EXTRACTOR_LAYOUT_UNSUPPORTED",
            detail: format!("{label}: {count} article blocks found; expected exactly one"),
        }),
    }
}

/// The single `<section id="...">` subtree anywhere in a document. Nested
/// sections are balanced inside their parent; comments are ignored; a nested
/// section with the same id is an explicit ambiguity error.
pub(crate) fn section_node<'a, 'b>(
    root: &'b HtmlNode<'a>,
    section_id: &str,
    label: &str,
) -> Result<&'b HtmlNode<'a>, ContentError> {
    let sections: Vec<&HtmlNode<'a>> = root
        .descendants_named("section")
        .into_iter()
        .filter(|node| node.attr("id").as_deref() == Some(section_id))
        .collect();
    match sections.len() {
        1 => Ok(sections[0]),
        0 => Err(wiki_error(
            "WIKI_SECTION_NOT_FOUND",
            format!("{label}: section #{section_id} was not found; page layout is unsupported"),
        )),
        _ => Err(wiki_error(
            "WIKI_SECTION_AMBIGUOUS",
            format!("{label}: duplicate section #{section_id}"),
        )),
    }
}

fn render_all_text(node: &HtmlNode<'_>, out: &mut String) {
    if node.is_text() {
        out.push_str(&decode_entities(node.text));
        return;
    }
    for child in &node.children {
        render_all_text(child, out);
    }
}

fn render_english_node(
    node: &HtmlNode<'_>,
    out: &mut String,
    english_spans: &mut Vec<String>,
    other_spans: &mut Vec<(String, String)>,
) {
    if node.is_text() {
        out.push_str(&decode_entities(node.text));
        return;
    }
    if node.tag == "span"
        && let Some(language) = node.attr("data-in")
    {
        let normalized = language.trim().to_ascii_lowercase();
        if normalized == "en" {
            let mut inner = String::new();
            for child in &node.children {
                render_english_node(child, &mut inner, english_spans, other_spans);
            }
            let collapsed = collapse_js_whitespace(&inner);
            english_spans.push(collapsed);
            out.push_str(&inner);
            return;
        }
        let mut all = String::new();
        render_all_text(node, &mut all);
        other_spans.push((normalized, collapse_js_whitespace(&all)));
        return;
    }
    for child in &node.children {
        render_english_node(child, out, english_spans, other_spans);
    }
}

/// Complete normalized English view of a node: English (`data-in="en"`)
/// spans contribute their text (including legitimate nested formatting
/// markup), spans marked for another language are omitted from the view and
/// recorded separately, comments/script bodies never contribute, and bare
/// text outside spans is kept. Every English span that contributes is listed
/// in document order so callers can reject multiple applicable English
/// values instead of trusting the first one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EnglishRender {
    pub text: String,
    pub english_spans: Vec<String>,
    pub other_spans: Vec<(String, String)>,
}

pub(crate) fn render_english(node: &HtmlNode<'_>) -> EnglishRender {
    let mut out = String::new();
    let mut english_spans = Vec::new();
    let mut other_spans = Vec::new();
    render_english_node(node, &mut out, &mut english_spans, &mut other_spans);
    EnglishRender {
        text: collapse_js_whitespace(&out),
        english_spans,
        other_spans,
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
