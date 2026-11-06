use std::rc::Rc;

use gpui::{App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window};
use ui::prelude::*;

use crate::{HighlightedLine, styled_line};

const LINE_HEIGHT: f32 = 19.;
const TEXT_SIZE: f32 = 12.5;

#[derive(IntoElement)]
pub struct CodeBlock {
    id: ElementId,
    lines: Rc<[HighlightedLine]>,
    line_numbers: bool,
    fill: bool,
}

impl CodeBlock {
    pub fn new(id: impl Into<ElementId>, lines: Rc<[HighlightedLine]>) -> Self {
        Self {
            id: id.into(),
            lines,
            line_numbers: false,
            fill: false,
        }
    }

    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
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
        let gutter = ui::mono_scaled(18. + digits.max(2) as f32 * 8.5, cx);
        let line_height = ui::mono_scaled(LINE_HEIGHT, cx);
        let text_size = ui::mono_scaled(TEXT_SIZE, cx);

        let rows = self.lines.iter().enumerate().map(|(ix, line)| {
            h_flex()
                .h(line_height)
                .flex_none()
                .when(self.line_numbers, |this| {
                    this.child(
                        div()
                            .w(gutter)
                            .flex_none()
                            .pr_3()
                            .text_right()
                            .whitespace_nowrap()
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
            .when(self.fill, |this| this.h_full())
            .overflow_y_scroll()
            .font_mono(cx)
            .text_size(text_size)
            .line_height(line_height)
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
