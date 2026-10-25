use gpui::{
    AnyElement, App, BoxShadow, ElementId, FontWeight, InteractiveElement, IntoElement,
    ParentElement, RenderOnce, SharedString, Styled, Window, div, point, prelude::FluentBuilder,
    px,
};
use theme::ActiveTheme;

use crate::{Color, Icon, IconName, IconSize, StyledExt, h_flex, v_flex};

#[derive(IntoElement)]
pub struct TextField {
    id: ElementId,
    label: Option<SharedString>,
    placeholder: SharedString,
    value: Option<SharedString>,
    icon: Option<IconName>,
    end_slot: Option<AnyElement>,
    hint: Option<SharedString>,
    focused: bool,
    masked: bool,
    mono: bool,
    compact: bool,
}

impl TextField {
    pub fn new(id: impl Into<ElementId>, placeholder: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: None,
            placeholder: placeholder.into(),
            value: None,
            icon: None,
            end_slot: None,
            hint: None,
            focused: false,
            masked: false,
            mono: false,
            compact: false,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = Some(value.into());
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn end_slot(mut self, element: impl IntoElement) -> Self {
        self.end_slot = Some(element.into_any_element());
        self
    }

    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn masked(mut self, masked: bool) -> Self {
        self.masked = masked;
        self
    }

    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }
}

impl RenderOnce for TextField {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = &cx.theme().colors;
        let (text, color) = match self.value {
            Some(value) if self.masked => ("•".repeat(value.len().min(16)).into(), colors.text),
            Some(value) => (value, colors.text),
            None => (self.placeholder, colors.text_placeholder),
        };

        let field = h_flex()
            .id(self.id)
            .w_full()
            .h(if self.compact { px(28.) } else { px(32.) })
            .px_2p5()
            .gap_2()
            .rounded_md()
            .bg(colors.input)
            .border_1()
            .cursor_text()
            .map(|this| {
                if self.focused {
                    this.border_color(colors.border_focused)
                        .shadow(vec![BoxShadow {
                            color: colors.accent.opacity(0.18),
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(0.),
                            spread_radius: px(3.),
                        }])
                } else {
                    this.border_color(colors.border)
                        .hover(|style| style.border_color(colors.text_disabled))
                }
            })
            .when_some(self.icon, |this, icon| {
                this.child(
                    Icon::new(icon)
                        .size(IconSize::Small)
                        .color(Color::Placeholder),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ellipsis()
                    .text_size(px(13.))
                    .text_color(color)
                    .when(self.mono, |this| this.font_mono(cx))
                    .child(text),
            )
            .when(self.focused, |this| {
                this.child(div().w(px(1.5)).h(px(15.)).bg(colors.editor_cursor))
            })
            .children(self.end_slot);

        v_flex()
            .w_full()
            .gap_1p5()
            .when_some(self.label, |this, label| {
                this.child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(colors.text_muted)
                        .child(label),
                )
            })
            .child(field)
            .when_some(self.hint, |this, hint| {
                this.child(
                    div()
                        .text_size(px(11.))
                        .text_color(colors.text_placeholder)
                        .child(hint),
                )
            })
    }
}
