use domain::{DriverFamily, DriverKind, NotificationLevel};
use gpui::{ClipboardItem, WeakEntity};
use ui::{ContextMenu, DriverMarkSize, EmptyState, prelude::*};

use crate::{ConnectionDialog, dialog::driver_matches};

fn default_url(driver: DriverKind) -> String {
    let info = driver.info();
    match info.default_port {
        Some(port) => format!(
            "{}://username@localhost:{port}/{}",
            info.scheme, info.default_database
        ),
        None => format!("{}://~/data/app.db", info.scheme),
    }
}

fn driver_menu(
    menu: ContextMenu,
    driver: DriverKind,
    dialog: WeakEntity<ConnectionDialog>,
) -> ContextMenu {
    let info = driver.info();
    let url = default_url(driver);
    menu.header(info.name)
        .entry(
            format!("Use {}", info.name),
            Some(IconName::Check),
            move |_, cx| {
                dialog
                    .update(cx, |this, cx| this.select_driver(driver, cx))
                    .ok();
            },
        )
        .entry("Copy default URL", Some(IconName::Link), move |_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
            session::notify(
                cx,
                NotificationLevel::Success,
                "Copied to clipboard",
                url.clone(),
            );
        })
        .separator()
        .entry("Driver notes", Some(IconName::Info), move |_, cx| {
            session::notify(
                cx,
                NotificationLevel::Info,
                format!("{} driver", info.name),
                format!(
                    "{} family · {} dialect · scheme {}://",
                    info.family.label(),
                    info.language.label(),
                    info.scheme
                ),
            );
        })
}

impl ConnectionDialog {
    pub(crate) fn render_driver_list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let query = self.query.clone();
        let groups: Vec<AnyElement> = DriverFamily::ALL
            .into_iter()
            .filter_map(|family| {
                let drivers: Vec<DriverKind> = family
                    .drivers()
                    .filter(|driver| driver_matches(*driver, &query))
                    .collect();
                if drivers.is_empty() {
                    return None;
                }
                Some(
                    v_flex()
                        .gap_0p5()
                        .child(
                            div().px_2().pb_1().child(
                                Label::new(family.label())
                                    .size(LabelSize::XSmall)
                                    .color(Color::Placeholder)
                                    .semibold(),
                            ),
                        )
                        .children(
                            drivers
                                .into_iter()
                                .map(|driver| self.render_driver(driver, cx)),
                        )
                        .into_any_element(),
                )
            })
            .collect();
        let empty = groups.is_empty();

        v_flex()
            .id("driver-list")
            .w(px(288.))
            .h_full()
            .flex_none()
            .overflow_y_scroll()
            .bg(colors.surface)
            .border_r_1()
            .border_color(colors.border_variant)
            .p_3()
            .gap_4()
            .child(self.search.clone())
            .children(groups)
            .when(empty, |this| {
                this.child(EmptyState::new(
                    IconName::Search,
                    "No drivers found",
                    "Search by name, family or initials, like PG or wide.",
                ))
            })
    }

    fn render_driver(
        &self,
        driver: DriverKind,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let info = driver.info();
        let selected = self.driver == driver;
        let meta = match info.default_port {
            Some(port) => format!("{} · :{port}", info.language.label()),
            None => format!("{} · embedded", info.language.label()),
        };
        let weak = cx.entity().downgrade();

        h_flex()
            .id(info.name)
            .w_full()
            .flex_none()
            .h(px(40.))
            .px_2()
            .gap_2p5()
            .rounded_md()
            .border_1()
            .cursor_pointer()
            .map(|this| {
                if selected {
                    this.bg(colors.element_selected)
                        .border_color(colors.accent.opacity(0.45))
                } else {
                    this.border_color(gpui::transparent_black())
                        .hover(|style| style.bg(colors.element_hover))
                }
            })
            .child(domain_ui::driver_mark(driver, DriverMarkSize::Medium))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(Label::new(info.name).medium())
                    .child(
                        Label::new(meta)
                            .size(LabelSize::XSmall)
                            .color(Color::Muted)
                            .mono(),
                    ),
            )
            .when(selected, |this| {
                this.child(
                    Icon::new(IconName::Check)
                        .size(IconSize::Small)
                        .color(Color::Accent),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| this.select_driver(driver, cx)))
            .context_menu(move |menu, _, _| driver_menu(menu, driver, weak.clone()))
    }
}
