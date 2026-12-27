//! Bounded, lossless Normal-offer text measurement and pagination.
//!
//! Only the existing `font16` printable-ASCII glyph domain is supported.
//! Unsupported Unicode/control characters fail with their role and byte
//! offset. Wrapping never trims, normalizes, ellipsizes, or inserts text:
//! repeated, leading, trailing, and line-boundary spaces remain in the source
//! spans. A wrap boundary consumes zero source bytes; an explicit `\n` consumes
//! its original byte and is recorded as a source break for reconstruction.
//!
//! Wrapping first uses exact source advances and the latest usable space,
//! hard-splitting only an overwide unbroken token. One bounded backward pass
//! then rebalances adjacent underfull lines by moving suffix words only when
//! the new pair fits and reduces raggedness. This is deterministic local
//! balancing, not a claim of source-engine paragraph layout. Every card is
//! paginated into the original two-row viewport after all text validates.

use std::fmt;
use std::ops::Range;

use d2s_classic_assets::ui::{ClassicUiFont, ClassicUiFontKind, ClassicUiRgba};
use d2s_client_api::normal_offer::{
    NormalOfferCard, NormalOfferCardContent, NormalOfferCardDetail, NormalOfferCardKey,
    NormalOfferCardText, NormalOfferContentUnsupported, NormalOfferDetailUnsupported,
    NormalOfferPosition, NormalOfferTextRole,
};

pub const NORMAL_OFFER_TEXT_MAX_BYTES_PER_CARD: usize = 1024 * 1024;
pub const NORMAL_OFFER_TEXT_MAX_GLYPHS_PER_CARD: usize = 65_536;
pub const NORMAL_OFFER_TEXT_MAX_PAGES_PER_CARD: usize = 4_096;
pub const NORMAL_OFFER_TEXT_LINES_PER_PAGE: usize = 2;
pub const NORMAL_OFFER_TEXT_MAX_LINES_PER_CARD: usize =
    NORMAL_OFFER_TEXT_MAX_PAGES_PER_CARD * NORMAL_OFFER_TEXT_LINES_PER_PAGE;
pub const NORMAL_OFFER_TEXT_LINE_WIDTH: u32 = 280;

/// Explicit statement of the lossless whitespace policy for host/review code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NormalOfferWhitespacePolicy {
    /// No Unicode normalization or ASCII-space removal/coalescing. Newlines
    /// are explicit source breaks; all other controls are unsupported.
    PreserveEverySourceByte,
}

/// Whether a line ends at an inserted wrap, a real source newline, or role end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NormalOfferTextBreak {
    Wrap,
    ExplicitNewline,
    RoleEnd,
}

/// One losslessly source-mapped measured line. `source_range` includes an
/// explicit trailing newline when present, while `text` contains only the
/// printable glyphs (which can be empty for a blank source line).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalOfferTextLine {
    role: NormalOfferTextRole,
    source_range: Range<usize>,
    text: String,
    total_advance: u32,
    color: ClassicUiRgba,
    break_kind: NormalOfferTextBreak,
}

impl NormalOfferTextLine {
    pub const fn role(&self) -> NormalOfferTextRole {
        self.role
    }

    pub fn source_range(&self) -> Range<usize> {
        self.source_range.clone()
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub const fn total_advance(&self) -> u32 {
        self.total_advance
    }

    pub const fn color(&self) -> ClassicUiRgba {
        self.color
    }

    pub const fn break_kind(&self) -> NormalOfferTextBreak {
        self.break_kind
    }

    pub const fn font(&self) -> ClassicUiFontKind {
        ClassicUiFontKind::Font16
    }
}

/// A bounded range in the card's complete role-ordered line list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NormalOfferTextPage {
    index: usize,
    line_start: usize,
    line_end: usize,
}

impl NormalOfferTextPage {
    pub const fn index(self) -> usize {
        self.index
    }

    pub const fn line_start(self) -> usize {
        self.line_start
    }

    pub const fn line_end(self) -> usize {
        self.line_end
    }

    pub const fn line_count(self) -> usize {
        self.line_end - self.line_start
    }
}

/// Complete prepared copy for one card. No text is dropped when a page is not
/// selected: pagination is only a local viewport over this full preparation.
#[derive(Clone, Debug)]
pub struct PreparedNormalOfferText {
    position: NormalOfferPosition,
    key: NormalOfferCardKey,
    lines: Vec<NormalOfferTextLine>,
    pages: Vec<NormalOfferTextPage>,
    source_bytes: usize,
    glyph_count: usize,
}

impl PreparedNormalOfferText {
    pub const fn position(&self) -> NormalOfferPosition {
        self.position
    }

    pub const fn key(&self) -> NormalOfferCardKey {
        self.key
    }

    pub fn lines(&self) -> &[NormalOfferTextLine] {
        &self.lines
    }

    pub fn pages(&self) -> &[NormalOfferTextPage] {
        &self.pages
    }

    pub const fn source_bytes(&self) -> usize {
        self.source_bytes
    }

    pub const fn glyph_count(&self) -> usize {
        self.glyph_count
    }

    pub const fn whitespace_policy(&self) -> NormalOfferWhitespacePolicy {
        NormalOfferWhitespacePolicy::PreserveEverySourceByte
    }

    pub fn page(&self, index: usize) -> Option<NormalOfferTextPage> {
        self.pages.get(index).copied()
    }

    pub fn page_lines(&self, page: NormalOfferTextPage) -> &[NormalOfferTextLine] {
        &self.lines[page.line_start..page.line_end]
    }

    /// Reconstruct one complete supplied role across every page. This restores
    /// all spaces and explicit newlines, not merely the visible current page.
    pub fn reconstruct_role(&self, role: NormalOfferTextRole) -> Option<String> {
        let mut lines = self
            .lines
            .iter()
            .filter(|line| line.role == role)
            .peekable();
        lines.peek()?;
        let mut reconstructed = String::new();
        let mut expected_start = 0;
        for line in lines {
            assert_eq!(
                line.source_range.start, expected_start,
                "validated role source ranges remain contiguous"
            );
            expected_start = line.source_range.end;
            reconstructed.push_str(&line.text);
            if line.break_kind == NormalOfferTextBreak::ExplicitNewline {
                reconstructed.push('\n');
            }
        }
        Some(reconstructed)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalOfferTextError {
    UnsupportedContent {
        position: NormalOfferPosition,
        key: NormalOfferCardKey,
        reason: NormalOfferContentUnsupported,
    },
    UnsupportedDetail {
        position: NormalOfferPosition,
        key: NormalOfferCardKey,
        reason: NormalOfferDetailUnsupported,
    },
    BytesExceeded {
        position: NormalOfferPosition,
        key: NormalOfferCardKey,
        found: usize,
        max: usize,
    },
    GlyphLimitExceeded {
        position: NormalOfferPosition,
        key: NormalOfferCardKey,
        found: usize,
        max: usize,
    },
    PageLimitExceeded {
        position: NormalOfferPosition,
        key: NormalOfferCardKey,
        max: usize,
    },
    UnsupportedCharacter {
        position: NormalOfferPosition,
        role: NormalOfferTextRole,
        character: char,
        byte_offset: usize,
    },
    MissingGlyph {
        position: NormalOfferPosition,
        role: NormalOfferTextRole,
        code: u8,
    },
    AdvanceOverflow {
        position: NormalOfferPosition,
        role: NormalOfferTextRole,
    },
    LineOverflow {
        position: NormalOfferPosition,
        role: NormalOfferTextRole,
        width: u32,
        max: u32,
    },
}

impl fmt::Display for NormalOfferTextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Normal-offer text preparation failed: {self:?}")
    }
}

impl std::error::Error for NormalOfferTextError {}

/// Measure and paginate all supplied copy. Explicit unsupported content or
/// detail is a typed error; it is never replaced with plausible fallback text.
pub fn prepare_normal_offer_text(
    card: &NormalOfferCard,
    font: &ClassicUiFont,
    title_color: ClassicUiRgba,
    body_color: ClassicUiRgba,
    width: u32,
) -> Result<PreparedNormalOfferText, NormalOfferTextError> {
    debug_assert_eq!(font.kind(), ClassicUiFontKind::Font16);
    debug_assert_eq!(width, NORMAL_OFFER_TEXT_LINE_WIDTH);
    let text = match card.content() {
        NormalOfferCardContent::SourceBacked(text) => text.as_ref(),
        NormalOfferCardContent::Unsupported(reason) => {
            return Err(NormalOfferTextError::UnsupportedContent {
                position: card.position(),
                key: card.key(),
                reason: *reason,
            });
        }
    };
    if let NormalOfferCardDetail::Unsupported(reason) = text.detail() {
        return Err(NormalOfferTextError::UnsupportedDetail {
            position: card.position(),
            key: card.key(),
            reason: *reason,
        });
    }

    let mut supplied = Vec::with_capacity(5);
    let mut source_bytes = 0usize;
    for (role, localized) in [
        (NormalOfferTextRole::Title, text.title()),
        (NormalOfferTextRole::Subtitle, text.subtitle()),
        (NormalOfferTextRole::Brief, text.brief()),
        (NormalOfferTextRole::Description, text.description()),
    ] {
        source_bytes = source_bytes.checked_add(localized.text().len()).ok_or(
            NormalOfferTextError::BytesExceeded {
                position: card.position(),
                key: card.key(),
                found: usize::MAX,
                max: NORMAL_OFFER_TEXT_MAX_BYTES_PER_CARD,
            },
        )?;
        supplied.push((role, localized.text()));
    }
    if let NormalOfferCardDetail::Provided(detail) = text.detail() {
        source_bytes = source_bytes.checked_add(detail.text().len()).ok_or(
            NormalOfferTextError::BytesExceeded {
                position: card.position(),
                key: card.key(),
                found: usize::MAX,
                max: NORMAL_OFFER_TEXT_MAX_BYTES_PER_CARD,
            },
        )?;
        supplied.push((NormalOfferTextRole::Detail, detail.text()));
    }
    if source_bytes > NORMAL_OFFER_TEXT_MAX_BYTES_PER_CARD {
        return Err(NormalOfferTextError::BytesExceeded {
            position: card.position(),
            key: card.key(),
            found: source_bytes,
            max: NORMAL_OFFER_TEXT_MAX_BYTES_PER_CARD,
        });
    }
    if font.kind() != ClassicUiFontKind::Font16 || width != NORMAL_OFFER_TEXT_LINE_WIDTH {
        return Err(NormalOfferTextError::LineOverflow {
            position: card.position(),
            role: NormalOfferTextRole::Title,
            width,
            max: NORMAL_OFFER_TEXT_LINE_WIDTH,
        });
    }

    let mut lines = Vec::new();
    let mut glyph_count = 0usize;
    for (role, source) in supplied {
        let color = if role == NormalOfferTextRole::Title {
            title_color
        } else {
            body_color
        };
        prepare_role(
            RoleContext {
                card,
                font,
                color,
                width,
            },
            role,
            source,
            &mut glyph_count,
            &mut lines,
        )?;
    }

    let pages = lines
        .chunks(NORMAL_OFFER_TEXT_LINES_PER_PAGE)
        .enumerate()
        .map(|(index, chunk)| {
            let line_start = index * NORMAL_OFFER_TEXT_LINES_PER_PAGE;
            NormalOfferTextPage {
                index,
                line_start,
                line_end: line_start + chunk.len(),
            }
        })
        .collect();
    Ok(PreparedNormalOfferText {
        position: card.position(),
        key: card.key(),
        lines,
        pages,
        source_bytes,
        glyph_count,
    })
}

#[derive(Clone, Debug)]
struct SourceSpan {
    range: Range<usize>,
    break_kind: NormalOfferTextBreak,
}

#[derive(Clone, Copy)]
struct RoleContext<'a> {
    card: &'a NormalOfferCard,
    font: &'a ClassicUiFont,
    color: ClassicUiRgba,
    width: u32,
}

fn prepare_role(
    context: RoleContext<'_>,
    role: NormalOfferTextRole,
    source: &str,
    glyph_count: &mut usize,
    output: &mut Vec<NormalOfferTextLine>,
) -> Result<(), NormalOfferTextError> {
    let RoleContext {
        card,
        font,
        color,
        width,
    } = context;
    validate_characters(card.position(), role, source)?;
    *glyph_count = glyph_count
        .checked_add(source.bytes().filter(|byte| *byte != b'\n').count())
        .ok_or(NormalOfferTextError::GlyphLimitExceeded {
            position: card.position(),
            key: card.key(),
            found: usize::MAX,
            max: NORMAL_OFFER_TEXT_MAX_GLYPHS_PER_CARD,
        })?;
    if *glyph_count > NORMAL_OFFER_TEXT_MAX_GLYPHS_PER_CARD {
        return Err(NormalOfferTextError::GlyphLimitExceeded {
            position: card.position(),
            key: card.key(),
            found: *glyph_count,
            max: NORMAL_OFFER_TEXT_MAX_GLYPHS_PER_CARD,
        });
    }

    let spans = source_spans(card.position(), card.key(), role, font, source, width)?;
    if output.len() + spans.len() > NORMAL_OFFER_TEXT_MAX_LINES_PER_CARD {
        return Err(NormalOfferTextError::PageLimitExceeded {
            position: card.position(),
            key: card.key(),
            max: NORMAL_OFFER_TEXT_MAX_PAGES_PER_CARD,
        });
    }
    for span in spans {
        let consumed_newline = span.break_kind == NormalOfferTextBreak::ExplicitNewline;
        let printable_end = if consumed_newline {
            span.range.end - 1
        } else {
            span.range.end
        };
        let text = &source[span.range.start..printable_end];
        let measured = measure(font, text).map_err(|error| match error {
            MeasureError::MissingGlyph { code } => NormalOfferTextError::MissingGlyph {
                position: card.position(),
                role,
                code,
            },
            MeasureError::AdvanceOverflow => NormalOfferTextError::AdvanceOverflow {
                position: card.position(),
                role,
            },
        })?;
        let total_advance =
            u32::try_from(measured).map_err(|_| NormalOfferTextError::AdvanceOverflow {
                position: card.position(),
                role,
            })?;
        if total_advance > width {
            return Err(NormalOfferTextError::LineOverflow {
                position: card.position(),
                role,
                width: total_advance,
                max: width,
            });
        }
        output.push(NormalOfferTextLine {
            role,
            source_range: span.range,
            text: text.to_string(),
            total_advance,
            color,
            break_kind: span.break_kind,
        });
    }
    Ok(())
}

fn validate_characters(
    position: NormalOfferPosition,
    role: NormalOfferTextRole,
    source: &str,
) -> Result<(), NormalOfferTextError> {
    for (byte_offset, character) in source.char_indices() {
        if character != '\n' && character != ' ' && !character.is_ascii_graphic() {
            return Err(NormalOfferTextError::UnsupportedCharacter {
                position,
                role,
                character,
                byte_offset,
            });
        }
    }
    Ok(())
}

fn source_spans(
    position: NormalOfferPosition,
    key: NormalOfferCardKey,
    role: NormalOfferTextRole,
    font: &ClassicUiFont,
    source: &str,
    width: u32,
) -> Result<Vec<SourceSpan>, NormalOfferTextError> {
    let mut result = Vec::new();
    let mut paragraph_start = 0usize;
    for (index, byte) in source.bytes().enumerate() {
        if byte != b'\n' {
            continue;
        }
        let mut spans = wrap_paragraph(
            position,
            role,
            font,
            &source[paragraph_start..index],
            paragraph_start,
            width,
        )?;
        let last = spans
            .last_mut()
            .expect("an empty paragraph has one measured blank line");
        last.range.end += 1;
        last.break_kind = NormalOfferTextBreak::ExplicitNewline;
        ensure_line_budget(position, key, result.len() + spans.len())?;
        result.extend(spans);
        paragraph_start = index + 1;
    }
    let mut spans = wrap_paragraph(
        position,
        role,
        font,
        &source[paragraph_start..],
        paragraph_start,
        width,
    )?;
    spans
        .last_mut()
        .expect("an empty final paragraph has one measured blank line")
        .break_kind = NormalOfferTextBreak::RoleEnd;
    ensure_line_budget(position, key, result.len() + spans.len())?;
    result.extend(spans);
    Ok(result)
}

fn ensure_line_budget(
    position: NormalOfferPosition,
    key: NormalOfferCardKey,
    count: usize,
) -> Result<(), NormalOfferTextError> {
    if count > NORMAL_OFFER_TEXT_MAX_LINES_PER_CARD {
        Err(NormalOfferTextError::PageLimitExceeded {
            position,
            key,
            max: NORMAL_OFFER_TEXT_MAX_PAGES_PER_CARD,
        })
    } else {
        Ok(())
    }
}

fn wrap_paragraph(
    position: NormalOfferPosition,
    role: NormalOfferTextRole,
    font: &ClassicUiFont,
    text: &str,
    source_offset: usize,
    width: u32,
) -> Result<Vec<SourceSpan>, NormalOfferTextError> {
    if text.is_empty() {
        return Ok(vec![SourceSpan {
            range: source_offset..source_offset,
            break_kind: NormalOfferTextBreak::Wrap,
        }]);
    }
    let mut spans = Vec::new();
    let mut start = 0usize;
    while start < text.len() {
        let end = greedy_break(position, role, font, text, start, width)?;
        spans.push(SourceSpan {
            range: source_offset + start..source_offset + end,
            break_kind: NormalOfferTextBreak::Wrap,
        });
        start = end;
    }
    rebalance_backward(position, role, font, text, &mut spans, source_offset, width)?;
    Ok(spans)
}

fn greedy_break(
    position: NormalOfferPosition,
    role: NormalOfferTextRole,
    font: &ClassicUiFont,
    text: &str,
    start: usize,
    width: u32,
) -> Result<usize, NormalOfferTextError> {
    let mut pen = 0i32;
    let mut last_space_break = None;
    for relative in start..text.len() {
        let byte = text.as_bytes()[relative];
        let advance = glyph_advance(position, role, font, byte)?;
        let next = pen
            .checked_add(advance)
            .ok_or(NormalOfferTextError::AdvanceOverflow { position, role })?;
        if next > width as i32 && relative > start {
            if let Some(break_at) = last_space_break
                && break_at > start
                && text[start..break_at].bytes().any(|byte| byte != b' ')
            {
                return Ok(break_at);
            }
            return Ok(relative);
        }
        pen = next;
        if byte == b' ' {
            last_space_break = Some(relative + 1);
        }
    }
    Ok(text.len())
}

#[derive(Clone, Copy)]
struct MeasuredSpan {
    start: usize,
    end: usize,
    width: i32,
}

/// Bounded adjacent-pair rebalancing. Each accepted move strictly shifts the
/// boundary backward, so at most one pass over the paragraph is possible.
fn rebalance_backward(
    position: NormalOfferPosition,
    role: NormalOfferTextRole,
    font: &ClassicUiFont,
    text: &str,
    spans: &mut [SourceSpan],
    source_offset: usize,
    width: u32,
) -> Result<(), NormalOfferTextError> {
    let mut measured = measure_spans(position, role, font, text, spans, source_offset)?;
    for pair_index in (1..spans.len()).rev() {
        loop {
            if measured[pair_index - 1].width <= measured[pair_index].width {
                break;
            }
            let before = measured[pair_index - 1]
                .width
                .abs_diff(measured[pair_index].width);
            let boundary = measured[pair_index].start;
            let Some(candidate) = suffix_word_start(text, measured[pair_index - 1].start, boundary)
            else {
                break;
            };
            let first_width = measure_range(
                position,
                role,
                font,
                text,
                measured[pair_index - 1].start,
                candidate,
            )?;
            let second_width = measure_range(
                position,
                role,
                font,
                text,
                candidate,
                measured[pair_index].end,
            )?;
            if second_width > width as i32 {
                break;
            }
            let after = first_width.abs_diff(second_width);
            if after >= before {
                break;
            }
            spans[pair_index - 1].range.end = source_offset + candidate;
            spans[pair_index].range.start = source_offset + candidate;
            measured[pair_index - 1].end = candidate;
            measured[pair_index - 1].width = first_width;
            measured[pair_index].start = candidate;
            measured[pair_index].width = second_width;
        }
    }
    Ok(())
}

fn suffix_word_start(text: &str, start: usize, end: usize) -> Option<usize> {
    if end <= start {
        return None;
    }
    let mut cursor = end;
    while cursor > start && text.as_bytes()[cursor - 1] == b' ' {
        cursor -= 1;
    }
    while cursor > start && text.as_bytes()[cursor - 1] != b' ' {
        cursor -= 1;
    }
    if cursor == start || !text[start..cursor].bytes().any(|byte| byte != b' ') {
        None
    } else {
        Some(cursor)
    }
}

fn measure_spans(
    position: NormalOfferPosition,
    role: NormalOfferTextRole,
    font: &ClassicUiFont,
    text: &str,
    spans: &[SourceSpan],
    source_offset: usize,
) -> Result<Vec<MeasuredSpan>, NormalOfferTextError> {
    spans
        .iter()
        .map(|span| {
            let start = span.range.start - source_offset;
            let end = span.range.end - source_offset;
            Ok(MeasuredSpan {
                start,
                end,
                width: measure_range(position, role, font, text, start, end)?,
            })
        })
        .collect()
}

fn measure_range(
    position: NormalOfferPosition,
    role: NormalOfferTextRole,
    font: &ClassicUiFont,
    text: &str,
    start: usize,
    end: usize,
) -> Result<i32, NormalOfferTextError> {
    let mut pen = 0i32;
    for byte in text.as_bytes()[start..end].iter().copied() {
        pen = pen
            .checked_add(glyph_advance(position, role, font, byte)?)
            .ok_or(NormalOfferTextError::AdvanceOverflow { position, role })?;
    }
    Ok(pen)
}

fn glyph_advance(
    position: NormalOfferPosition,
    role: NormalOfferTextRole,
    font: &ClassicUiFont,
    code: u8,
) -> Result<i32, NormalOfferTextError> {
    font.glyph(code)
        .map(|glyph| glyph.advance)
        .map_err(|_| NormalOfferTextError::MissingGlyph {
            position,
            role,
            code,
        })
}

#[derive(Clone, Copy, Debug)]
enum MeasureError {
    MissingGlyph { code: u8 },
    AdvanceOverflow,
}

fn measure(font: &ClassicUiFont, text: &str) -> Result<i32, MeasureError> {
    let mut pen = 0i32;
    for byte in text.bytes() {
        let glyph = font
            .glyph(byte)
            .map_err(|_| MeasureError::MissingGlyph { code: byte })?;
        pen = pen
            .checked_add(glyph.advance)
            .ok_or(MeasureError::AdvanceOverflow)?;
    }
    Ok(pen)
}

/// Role strings retained for downstream source/locale assertions without
/// exposing mutable DTO fields.
pub fn supplied_role_text(text: &NormalOfferCardText, role: NormalOfferTextRole) -> Option<&str> {
    match role {
        NormalOfferTextRole::Title => Some(text.title().text()),
        NormalOfferTextRole::Subtitle => Some(text.subtitle().text()),
        NormalOfferTextRole::Brief => Some(text.brief().text()),
        NormalOfferTextRole::Description => Some(text.description().text()),
        NormalOfferTextRole::Detail => match text.detail() {
            NormalOfferCardDetail::Provided(detail) => Some(detail.text()),
            NormalOfferCardDetail::NotProvided | NormalOfferCardDetail::Unsupported(_) => None,
        },
    }
}
