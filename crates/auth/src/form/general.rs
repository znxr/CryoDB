use domain::Environment;
use session::{ENVIRONMENTS, environment_name};
use ui::prelude::*;

use crate::{connect_screen::ConnectScreen, drivers, form::control, model::ColorTag};

impl ConnectScreen {
    pub(crate) fn general_summary(&self) -> SharedString {
        match self.form.color {
            ColorTag::None => ui::translate(&self.form.group).into(),
            color => format!("{} · {}", ui::translate(&self.form.group), t(color.label())).into(),
        }
    }

    pub(crate) fn set_environment(&mut self, environment: Environment, cx: &mut Context<Self>) {
        if self.form.environment == environment {
            return;
        }
        self.form.environment = environment;
        if environment == Environment::Production {
            self.form.read_only = true;
            self.form.confirm_destructive = true;
        }
        cx.notify();
    }

    pub(crate) fn render_environments(&self, cx: &mut Context<Self>) -> Div {
        let colors = cx.theme().colors;
        let chips: Vec<AnyElement> = ENVIRONMENTS
            .into_iter()
            .map(|environment| {
                let selected = self.form.environment == environment;
                let color = domain_ui::environment_color(environment).hsla(cx);
                h_flex()
                    .id(environment.label())
                    .h(rems_from_px(28.))
                    .px_2p5()
                    .gap_1p5()
                    .rounded_md()
                    .border_1()
                    .cursor_pointer()
                    .text_size(rems_from_px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .map(|this| {
                        if selected {
                            this.bg(color.opacity(0.14))
                                .border_color(color.opacity(0.5))
                                .text_color(color)
                        } else {
                            this.bg(colors.input)
                                .border_color(colors.border)
                                .text_color(colors.text_muted)
                                .hover(|style| style.text_color(colors.text))
                        }
                    })
                    .child(div().size(rems_from_px(6.)).rounded_full().bg(color))
                    .child(environment_name(environment))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.set_environment(environment, cx)),
                    )
                    .into_any_element()
            })
            .collect();
        h_flex().flex_wrap().gap_1().children(chips)
    }

    fn render_colors(&self, cx: &mut Context<Self>) -> Div {
        let colors = cx.theme().colors;
        let swatches: Vec<AnyElement> = ColorTag::ALL
            .into_iter()
            .enumerate()
            .map(|(ix, tag)| {
                let selected = self.form.color == tag;
                let fill = tag.color().map(|color| color.hsla(cx));
                div()
                    .id(("connect-color", ix))
                    .size(rems_from_px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_2()
                    .cursor_pointer()
                    .border_color(if selected {
                        colors.border_focused
                    } else {
                        gpui::transparent_black()
                    })
                    .child(match fill {
                        Some(fill) => div()
                            .size(rems_from_px(14.))
                            .rounded_full()
                            .bg(fill)
                            .into_any_element(),
                        None => div()
                            .size(rems_from_px(14.))
                            .rounded_full()
                            .border_1()
                            .border_color(colors.border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(IconName::Close)
                                    .size(IconSize::XSmall)
                                    .color(Color::Placeholder),
                            )
                            .into_any_element(),
                    })
                    .tooltip(ui::Tooltip::text(t(tag.label())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.form.color = tag;
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        h_flex().h(rems_from_px(28.)).gap_0p5().children(swatches)
    }

    fn render_group_select(&self, cx: &mut Context<Self>) -> Select {
        let weak = cx.entity().downgrade();
        let current = self.form.group.clone();
        let options = drivers::GROUPS.into_iter().map(|group| {
            let weak = weak.clone();
            SelectOption::new(t(group))
                .icon(IconName::Folder)
                .selected(current.as_ref() == group)
                .on_select(move |_, cx| {
                    weak.update(cx, |this, cx| {
                        this.form.group = SharedString::new_static(group);
                        cx.notify();
                    })
                    .ok();
                })
        });
        Select::new("connect-group", i18n::translate(&current))
            .icon(IconName::Folder)
            .full_width()
            .options(options)
    }

    pub(crate) fn render_general(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .gap_4()
            .child(control(t("Group"), self.render_group_select(cx), cx))
            .child(control(t("Color"), self.render_colors(cx), cx))
            .into_any_element()
    }
}
