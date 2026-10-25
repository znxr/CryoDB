use gpui::{FontStyle, HighlightStyle, StyledText};
use theme::SyntaxColors;

use crate::{HighlightedLine, TokenKind};

pub fn highlight_style(kind: TokenKind, syntax: &SyntaxColors) -> HighlightStyle {
    let color = match kind {
        TokenKind::Keyword => syntax.keyword,
        TokenKind::Function => syntax.function,
        TokenKind::Type => syntax.type_name,
        TokenKind::String => syntax.string,
        TokenKind::Number => syntax.number,
        TokenKind::Comment => syntax.comment,
        TokenKind::Operator => syntax.operator,
        TokenKind::Punctuation => syntax.punctuation,
        TokenKind::Constant => syntax.constant,
    };
    HighlightStyle {
        color: Some(color),
        font_style: (kind == TokenKind::Comment).then_some(FontStyle::Italic),
        ..Default::default()
    }
}

pub fn styled_line(line: &HighlightedLine, syntax: &SyntaxColors) -> StyledText {
    StyledText::new(line.text.clone()).with_highlights(
        line.tokens
            .iter()
            .map(|(range, kind)| (range.clone(), highlight_style(*kind, syntax))),
    )
}
