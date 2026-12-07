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
    Table {
        header: Vec<Inline>,
        right: Vec<bool>,
        rows: Vec<Vec<Inline>>,
    },
}

fn cells(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = line.strip_suffix('|').unwrap_or(line);
    let mut out = Vec::new();
    let mut current = String::new();
    let mut code = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' if chars.peek() == Some(&'|') => {
                current.push('|');
                chars.next();
            }
            '`' => {
                code = !code;
                current.push(ch);
            }
            '|' if !code => out.push(std::mem::take(&mut current).trim().to_string()),
            _ => current.push(ch),
        }
    }
    out.push(current.trim().to_string());
    out
}

fn separator(line: &str) -> Option<Vec<bool>> {
    let parts = cells(line);
    parts
        .iter()
        .all(|cell| {
            let cell = cell.trim();
            !cell.is_empty()
                && cell.contains('-')
                && cell.chars().all(|ch| matches!(ch, '-' | ':' | ' '))
        })
        .then(|| {
            parts
                .iter()
                .map(|cell| cell.trim().ends_with(':'))
                .collect()
        })
}

pub(crate) fn parse(source: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    for chunk in source.split("\n\n") {
        let mut paragraph: Vec<&str> = Vec::new();
        let lines: Vec<&str> = chunk.lines().collect();
        let mut ix = 0;
        while ix < lines.len() {
            let trimmed = lines[ix].trim();
            if trimmed.starts_with('|')
                && let Some(right) = lines.get(ix + 1).and_then(|next| separator(next))
            {
                flush(&mut paragraph, &mut blocks);
                let header: Vec<Inline> = cells(trimmed).iter().map(|cell| inline(cell)).collect();
                let width = header.len();
                let mut rows = Vec::new();
                ix += 2;
                while ix < lines.len() && lines[ix].trim().starts_with('|') {
                    let mut row: Vec<Inline> =
                        cells(lines[ix]).iter().map(|cell| inline(cell)).collect();
                    row.resize_with(width, || inline(""));
                    rows.push(row);
                    ix += 1;
                }
                let mut right = right;
                right.resize(width, false);
                blocks.push(Block::Table {
                    header,
                    right,
                    rows,
                });
                continue;
            }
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
            ix += 1;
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
                Block::Table {
                    header,
                    right,
                    rows,
                } => render_table(header, right, rows, cx),
            }
        }))
}

fn render_table(header: &[Inline], right: &[bool], rows: &[Vec<Inline>], cx: &App) -> AnyElement {
    let colors = cx.theme().colors;
    let widths: Vec<f32> = (0..header.len())
        .map(|column| {
            let longest = std::iter::once(&header[column])
                .chain(rows.iter().filter_map(|row| row.get(column)))
                .map(|cell| cell.text.chars().count())
                .max()
                .unwrap_or(0);
            (longest as f32 * 7.6 + 24.).clamp(56., 360.)
        })
        .collect();
    let cell = |inline: &Inline, column: usize, head: bool| {
        div()
            .flex_none()
            .w(px(widths[column]))
            .px_2()
            .py_1()
            .overflow_hidden()
            .when(right.get(column).copied().unwrap_or(false), |this| {
                this.text_right()
            })
            .when(head, |this| {
                this.font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.text_muted)
            })
            .when(column > 0, |this| {
                this.border_l_1().border_color(colors.border_variant)
            })
            .child(styled(inline, cx))
    };
    let id = header
        .iter()
        .map(|cell| cell.text.len())
        .sum::<usize>()
        .wrapping_add(rows.len() * 31);
    div()
        .id(("md-table", id))
        .w_full()
        .overflow_x_scroll()
        .child(
            v_flex()
                .flex_none()
                .rounded_md()
                .border_1()
                .border_color(colors.border_variant)
                .text_size(rems_from_px(12.5))
                .child(
                    h_flex()
                        .bg(colors.element)
                        .border_b_1()
                        .border_color(colors.border_variant)
                        .children(
                            header
                                .iter()
                                .enumerate()
                                .map(|(ix, inline)| cell(inline, ix, true)),
                        ),
                )
                .children(rows.iter().enumerate().map(|(row_ix, row)| {
                    h_flex()
                        .when(row_ix % 2 == 1, |this| {
                            this.bg(colors.element.opacity(0.35))
                        })
                        .when(row_ix + 1 < rows.len(), |this| {
                            this.border_b_1()
                                .border_color(colors.border_variant.opacity(0.6))
                        })
                        .children(
                            row.iter()
                                .enumerate()
                                .map(|(ix, inline)| cell(inline, ix, false)),
                        )
                })),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_markdown_tables() {
        let blocks =
            parse("Results:\n| id | name |\n|---:|---|\n| 1 | `Ann` |\n| 2 | Bob |\nDone.");
        assert_eq!(blocks.len(), 3);
        match &blocks[1] {
            Block::Table {
                header,
                right,
                rows,
            } => {
                assert_eq!(header.len(), 2);
                assert_eq!(right, &vec![true, false]);
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[0][1].text.as_ref(), "Ann");
            }
            _ => panic!("expected a table"),
        }
    }
}
