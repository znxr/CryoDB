use gpui::{
    App, Div, FontWeight, IntoElement, ParentElement, Pixels, RenderOnce, SharedString, Styled,
    Window, div, prelude::FluentBuilder, px,
};

use crate::{Color, StyledExt};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum LabelSize {
    XSmall,
    Small,
    #[default]
    Default,
    Large,
    Title,
}

impl LabelSize {
    pub fn px(self) -> Pixels {
        match self {
            Self::XSmall => px(11.),
            Self::Small => px(12.),
            Self::Default => px(13.),
            Self::Large => px(15.),
            Self::Title => px(17.),
        }
    }
}

#[derive(IntoElement)]
pub struct Label {
    text: SharedString,
    size: LabelSize,
    color: Color,
    weight: FontWeight,
    mono: bool,
    italic: bool,
    truncate: bool,
}

impl Label {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            size: LabelSize::default(),
            color: Color::default(),
            weight: FontWeight::NORMAL,
            mono: false,
            italic: false,
            truncate: false,
        }
    }

    pub fn size(mut self, size: LabelSize) -> Self {
        self.size = size;
        self
    }

    pub fn color(mut self, color: impl Into<Color>) -> Self {
        self.color = color.into();
        self
    }

    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.weight = weight;
        self
    }

    pub fn medium(self) -> Self {
        self.weight(FontWeight::MEDIUM)
    }

    pub fn semibold(self) -> Self {
        self.weight(FontWeight::SEMIBOLD)
    }

    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    pub fn truncate(mut self) -> Self {
        self.truncate = true;
        self
    }
}

impl RenderOnce for Label {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .when(self.mono, |this| this.font_mono(cx))
            .text_size(self.size.px())
            .text_color(self.color.hsla(cx))
            .font_weight(self.weight)
            .whitespace_nowrap()
            .when(self.italic, |this| this.italic())
            .when(self.truncate, |this| this.ellipsis())
            .child(self.text)
    }
}

pub(crate) fn wrapping_label(text: SharedString, cx: &App) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .text_size(LabelSize::Small.px())
        .line_height(px(16.))
        .text_color(Color::Default.hsla(cx))
        .child(text)
}
