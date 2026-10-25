use std::rc::Rc;

use gpui::{
    App, ElementId, IntoElement, RenderOnce, SharedString, Window, point, prelude::FluentBuilder,
    px,
};

use crate::{Button, ButtonSize, ButtonStyle, ContextMenuItem, IconName, deploy_context_menu};

type SelectHandler = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone)]
pub struct SelectOption {
    label: SharedString,
    icon: Option<IconName>,
    detail: Option<SharedString>,
    selected: bool,
    handler: Option<SelectHandler>,
}

impl SelectOption {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            detail: None,
            selected: false,
            handler: None,
        }
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn on_select(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.handler = Some(Rc::new(handler));
        self
    }

    fn menu_item(&self) -> ContextMenuItem {
        let mut item = ContextMenuItem::new(self.label.clone()).checked(self.selected);
        if let Some(icon) = self.icon {
            item = item.icon(icon);
        }
        if let Some(detail) = self.detail.clone() {
            item = item.detail(detail);
        }
        if let Some(handler) = self.handler.clone() {
            item = item.on_click(move |window, cx| handler(window, cx));
        }
        item
    }
}

#[derive(IntoElement)]
pub struct Select {
    id: ElementId,
    label: SharedString,
    icon: Option<IconName>,
    style: ButtonStyle,
    size: ButtonSize,
    placeholder: bool,
    disabled: bool,
    full_width: bool,
    tooltip: Option<SharedString>,
    options: Vec<SelectOption>,
}

impl Select {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            style: ButtonStyle::Subtle,
            size: ButtonSize::Default,
            placeholder: false,
            disabled: false,
            full_width: false,
            tooltip: None,
            options: Vec::new(),
        }
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn style(mut self, style: ButtonStyle) -> Self {
        self.style = style;
        self
    }

    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    pub fn placeholder(mut self, placeholder: bool) -> Self {
        self.placeholder = placeholder;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn full_width(mut self) -> Self {
        self.full_width = true;
        self
    }

    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    pub fn option(mut self, option: SelectOption) -> Self {
        self.options.push(option);
        self
    }

    pub fn options(mut self, options: impl IntoIterator<Item = SelectOption>) -> Self {
        self.options.extend(options);
        self
    }
}

impl RenderOnce for Select {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let options: Rc<[SelectOption]> = self.options.into();
        let menu_offset = point(px(0.), px(10.));

        Button::new(self.id, self.label)
            .style(self.style)
            .size(self.size)
            .end_icon(IconName::ChevronDown)
            .muted(self.placeholder)
            .disabled(self.disabled)
            .when(self.full_width, |this| this.full_width().spread())
            .when_some(self.icon, |this, icon| this.icon(icon))
            .when_some(self.tooltip, |this, tooltip| this.tooltip(tooltip))
            .on_click(move |event, window, cx| {
                let options = options.clone();
                deploy_context_menu(event.position() + menu_offset, window, cx, |menu, _, _| {
                    options
                        .iter()
                        .fold(menu, |menu, option| menu.item(option.menu_item()))
                });
            })
    }
}
