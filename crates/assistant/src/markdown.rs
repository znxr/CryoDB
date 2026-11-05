use std::ops::Range;

use gpui::{HighlightStyle, StyledText};
use ui::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SpanKind {
    Bold,
    Code,
}

pub(crate) struct Inline {
    pub text: SharedString,
    pub spans: Vec<(Range<usize>, SpanKind)>,
}

pub(crate) enum Block {
    Heading(Inline),
    Paragraph(Inline),
    Bullet(Inline),
    Numbered(SharedString, Inline),
}

pub(crate) fn parse(source: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    for chunk in source.split("\n\n") {
        let mut paragraph: Vec<&str> = Vec::new();
        for line in chunk.lines() {
            let trimmed = line.trim();
            if let Some(rest) = heading(trimmed) {
                flush(&mut paragraph, &mut blocks);
                blocks.push(Block::Heading(inline(rest)));
            } else if let Some(rest) = trimmed.strip_prefix("> ").filter(|_| paragraph.is_empty()) {
                paragraph.push(rest);
            } else if let Some(rest) = trimmed
                .strip_prefix("- ")
                .or_else(|| trimmed.strip_prefix("* "))
            {
                flush(&mut paragraph, &mut blocks);
                blocks.push(Block::Bullet(inline(rest)));
            } else if let Some((number, rest)) = numbered(trimmed) {
                flush(&mut paragraph, &mut blocks);
                blocks.push(Block::Numbered(number.into(), inline(rest)));
            } else if !trimmed.is_empty() {
                paragraph.push(trimmed);
            }
        }
        flush(&mut paragraph, &mut blocks);
    }
    blocks
}

fn heading(line: &str) -> Option<&str> {
    let hashes = line.chars().take_while(|ch| *ch == '#').count();
    (1..=6)
        .contains(&hashes)
        .then(|| line[hashes..].strip_prefix(' '))
        .flatten()
        .map(str::trim)
        .filter(|rest| !rest.is_empty())
}

fn numbered(line: &str) -> Option<(String, &str)> {
    let (head, rest) = line.split_once(". ")?;
    (!head.is_empty() && head.len() <= 2 && head.chars().all(|ch| ch.is_ascii_digit()))
        .then(|| (format!("{head}."), rest))
}

fn flush(paragraph: &mut Vec<&str>, blocks: &mut Vec<Block>) {
    if paragraph.is_empty() {
        return;
    }
    blocks.push(Block::Paragraph(inline(&paragraph.join(" "))));
    paragraph.clear();
}

pub(crate) fn inline(source: &str) -> Inline {
    let mut text = String::with_capacity(source.len());
    let mut spans = Vec::new();
    let mut bold: Option<usize> = None;
    let mut code: Option<usize> = None;
    let mut rest = source;
    while let Some(ch) = rest.chars().next() {
        if code.is_none() && rest.starts_with("**") {
            match bold.take() {
                Some(start) => spans.push((start..text.len(), SpanKind::Bold)),
                None => bold = Some(text.len()),
            }
            rest = &rest[2..];
            continue;
        }
        if ch == '`' {
            match code.take() {
                Some(start) => spans.push((start..text.len(), SpanKind::Code)),
                None => code = Some(text.len()),
            }
            rest = &rest[1..];
            continue;
        }
        text.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    spans.retain(|(range, _)| !range.is_empty());
    spans.sort_by_key(|(range, _)| range.start);
    Inline {
        text: text.into(),
        spans,
    }
}

pub(crate) fn styled(inline: &Inline, cx: &App) -> StyledText {
    let colors = cx.theme().colors;
    let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    let mut cursor = 0;
    for (range, kind) in &inline.spans {
        if range.start < cursor {
            continue;
        }
        let style = match kind {
            SpanKind::Bold => HighlightStyle {
                font_weight: Some(FontWeight::SEMIBOLD),
                color: Some(colors.text),
                ..Default::default()
            },
            SpanKind::Code => HighlightStyle {
                background_color: Some(colors.code_block),
                color: Some(colors.text_accent),
                ..Default::default()
            },
        };
        highlights.push((range.clone(), style));
        cursor = range.end;
    }
    StyledText::new(inline.text.clone()).with_highlights(highlights)
}

pub(crate) fn render_blocks(blocks: &[Block], cx: &App) -> Div {
    let colors = cx.theme().colors;
    v_flex()
        .w_full()
        .gap_2()
        .text_color(colors.text)
        .children(blocks.iter().map(|block| {
            match block {
                Block::Heading(inline) => div()
                    .w_full()
                    .pt_1()
                    .line_height(rems_from_px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(styled(inline, cx))
                    .into_any_element(),
                Block::Paragraph(inline) => div()
                    .w_full()
                    .line_height(rems_from_px(20.))
                    .child(styled(inline, cx))
                    .into_any_element(),
                Block::Bullet(inline) => h_flex()
                    .w_full()
                    .items_start()
                    .gap_2()
                    .pl_1()
                    .child(
                        div()
                            .mt(px(8.))
                            .size(rems_from_px(4.))
                            .flex_none()
                            .rounded_full()
                            .bg(colors.text_muted),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .line_height(rems_from_px(20.))
                            .child(styled(inline, cx)),
                    )
                    .into_any_element(),
                Block::Numbered(number, inline) => h_flex()
                    .w_full()
                    .items_start()
                    .gap_2()
                    .child(
                        div()
                            .flex_none()
                            .min_w(px(16.))
                            .line_height(rems_from_px(20.))
                            .text_color(colors.text_muted)
                            .child(number.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .line_height(rems_from_px(20.))
                            .child(styled(inline, cx)),
                    )
                    .into_any_element(),
            }
        }))
}
