use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Context, ElementId, InteractiveElement, IntoElement,
    ParentElement, Pixels, RenderOnce, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px,
};
use smallvec::SmallVec;
use theme::ActiveTheme;

use crate::{ContextMenu, ContextMenuBuilder, ContextMenuExt};

use super::ClickHandler;
use crate::{Color, Icon, IconName, IconSize, h_flex};

const INDENT: Pixels = px(14.);

#[derive(IntoElement)]
pub struct ListItem {
    id: ElementId,
    depth: usize,
    toggle: Option<bool>,
    start: Option<AnyElement>,
    end: Option<AnyElement>,
    children: SmallVec<[AnyElement; 2]>,
    selected: bool,
    height: Pixels,
    on_click: Option<ClickHandler>,
    context_menu: Option<ContextMenuBuilder>,
}

impl ListItem {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            depth: 0,
            toggle: None,
            start: None,
            end: None,
            children: SmallVec::new(),
            selected: false,
            height: px(26.),
            on_click: None,
            context_menu: None,
        }
    }

    pub fn depth(mut self, depth: usize) -> Self {
        self.depth = depth;
        self
    }

    pub fn toggle(mut self, expanded: Option<bool>) -> Self {
        self.toggle = expanded;
        self
    }

    pub fn start_slot(mut self, element: impl IntoElement) -> Self {
        self.start = Some(element.into_any_element());
        self
    }

    pub fn end_slot(mut self, element: impl IntoElement) -> Self {
        self.end = Some(element.into_any_element());
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn height(mut self, height: Pixels) -> Self {
        self.height = height;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }

    pub fn context_menu(
        mut self,
        builder: impl Fn(ContextMenu, &mut Window, &mut Context<ContextMenu>) -> ContextMenu + 'static,
    ) -> Self {
        self.context_menu = Some(Rc::new(builder));
        self
    }
}

impl ParentElement for ListItem {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for ListItem {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = &cx.theme().colors;
        let disclosure = match self.toggle {
            Some(expanded) => Icon::new(if expanded {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .size(IconSize::XSmall)
            .color(Color::IconMuted)
            .into_any_element(),
            None => div()
                .w(IconSize::XSmall.px())
                .flex_none()
                .into_any_element(),
        };

        h_flex()
            .id(self.id)
            .w_full()
            .min_w_0()
            .h(self.height)
            .flex_none()
            .pl(INDENT * self.depth as f32 + px(6.))
            .pr_2()
            .gap_1p5()
            .rounded_md()
            .cursor_pointer()
            .text_color(colors.text)
            .map(|this| {
                if self.selected {
                    this.bg(colors.element_selected)
                } else {
                    this.hover(|style| style.bg(colors.element_hover))
                }
            })
            .child(disclosure)
            .when_some(self.start, |this, start| {
                this.child(h_flex().flex_none().child(start))
            })
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .gap_1p5()
                    .children(content_slots(self.children)),
            )
            .when_some(self.end, |this, end| {
                this.child(h_flex().flex_none().ml_1p5().gap_1().child(end))
            })
            .when_some(self.on_click, |this, handler| {
                this.on_click(move |event, window, cx| handler(event, window, cx))
            })
            .when_some(self.context_menu, |this, builder| {
                this.context_menu(move |menu, window, cx| builder(menu, window, cx))
            })
    }
}

fn content_slots(children: SmallVec<[AnyElement; 2]>) -> impl Iterator<Item = AnyElement> {
    let last = children.len().saturating_sub(1);
    children.into_iter().enumerate().map(move |(ix, child)| {
        if ix == last {
            div().flex_1().min_w_0().child(child).into_any_element()
        } else {
            div().flex_none().child(child).into_any_element()
        }
    })
}
