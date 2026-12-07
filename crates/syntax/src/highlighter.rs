use std::ops::Range;

use gpui::SharedString;

pub use engine::sql_tokens::TokenKind;

#[derive(Clone, Debug)]
pub struct HighlightedLine {
    pub text: SharedString,
    pub tokens: Vec<(Range<usize>, TokenKind)>,
}

pub fn highlight(source: &str) -> Vec<HighlightedLine> {
    if source.is_empty() {
        return vec![highlight_line("")];
    }
    source.lines().map(highlight_line).collect()
}

pub fn highlight_line(line: &str) -> HighlightedLine {
    HighlightedLine {
        text: SharedString::from(line.to_owned()),
        tokens: engine::sql_tokens::tokens(line),
    }
}
