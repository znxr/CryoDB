use std::rc::Rc;

use gpui::{App, IntoElement, ParentElement, Pixels, RenderOnce, SharedString, Styled, Window};
use ui::prelude::*;

use crate::{HighlightedLine, styled_line};

const LINE_HEIGHT: Pixels = px(19.);
const TEXT_SIZE: Pixels = px(12.5);

#[derive(IntoElement)]
pub struct CodeBlock {
    id: ElementId,
    lines: Rc<[HighlightedLine]>,
    line_numbers: bool,
}

impl CodeBlock {
    pub fn new(id: impl Into<ElementId>, lines: Rc<[HighlightedLine]>) -> Self {
        Self {
            id: id.into(),
            lines,
            line_numbers: false,
        }
    }

    pub fn line_numbers(mut self, line_numbers: bool) -> Self {
        self.line_numbers = line_numbers;
        self
    }
}

impl RenderOnce for CodeBlock {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let colors = theme.colors;
        let syntax = theme.syntax;
        let digits = self.lines.len().to_string().len();
        let gutter = px(10. + digits as f32 * 8.);

        let rows = self.lines.iter().enumerate().map(|(ix, line)| {
            h_flex()
                .h(LINE_HEIGHT)
                .flex_none()
                .when(self.line_numbers, |this| {
                    this.child(
                        div()
                            .w(gutter)
                            .flex_none()
                            .pr_3()
                            .text_right()
                            .text_color(colors.editor_line_number)
                            .child(SharedString::from((ix + 1).to_string())),
                    )
                })
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_color(syntax.identifier)
                        .child(styled_line(line, &syntax)),
                )
        });

        div()
            .id(self.id)
            .w_full()
            .overflow_y_scroll()
            .font_mono(cx)
            .text_size(TEXT_SIZE)
            .line_height(LINE_HEIGHT)
            .bg(colors.code_block)
            .border_1()
            .border_color(colors.border_variant)
            .rounded_md()
            .px_3()
            .py_2()
            .child(
                div()
                    .id("code-block-scroll-x")
                    .w_full()
                    .overflow_x_scroll()
                    .child(v_flex().children(rows)),
            )
    }
}
