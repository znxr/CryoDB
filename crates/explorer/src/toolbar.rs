use actions::workspace::NewConnection;
use gpui::{Action, WeakEntity};
use ui::{ContextMenu, SectionHeader, deploy_context_menu, prelude::*};

use crate::{Explorer, tree::SortMode};

fn options_menu(menu: ContextMenu, explorer: WeakEntity<Explorer>, cx: &App) -> ContextMenu {
    let Some(entity) = explorer.upgrade() else {
        return menu;
    };
    let options = &entity.read(cx).options;
    let (show_system, show_counts, sort) = (options.show_system, options.show_counts, options.sort);

    let menu = menu.header(t("View options")).item(
        ContextMenuItem::new(t("Show system schemas"))
            .icon(IconName::Shield)
            .checked(show_system)
            .on_click({
                let explorer = explorer.clone();
                move |_, cx| {
                    explorer.update(cx, |this, cx| this.toggle_system(cx)).ok();
                }
            }),
    );
    let menu = menu.item(
        ContextMenuItem::new(t("Show row counts"))
            .icon(IconName::Hash)
            .checked(show_counts)
            .on_click({
                let explorer = explorer.clone();
                move |_, cx| {
                    explorer.update(cx, |this, cx| this.toggle_counts(cx)).ok();
                }
            }),
    );
    menu.separator().submenu(
        t("Sort by"),
        Some(IconName::ListFilter),
        move |menu, _, _| {
            SortMode::ALL.into_iter().fold(menu, |menu, mode| {
                let explorer = explorer.clone();
                menu.item(
                    ContextMenuItem::new(mode.label())
                        .checked(sort == mode)
                        .on_click(move |_, cx| {
                            explorer.update(cx, |this, cx| this.set_sort(mode, cx)).ok();
                        }),
                )
            })
        },
    )
}

impl Explorer {
    pub(crate) fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let refresh = if self.refreshing {
            h_flex()
                .id("explorer-refreshing")
                .size(ButtonSize::Compact.height())
                .justify_center()
                .child(
                    Spinner::new()
                        .id("explorer-refresh-spinner")
                        .size(IconSize::Small),
                )
                .tooltip(Tooltip::text(t("Refreshing…")))
                .into_any_element()
        } else {
            IconButton::new("explorer-refresh", IconName::Refresh)
                .size(ButtonSize::Compact)
                .tooltip(t("Refresh catalog"))
                .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
                .into_any_element()
        };
        let weak = cx.entity().downgrade();

        SectionHeader::new(t("CONNECTIONS"))
            .action(refresh)
            .action(
                IconButton::new("explorer-new", IconName::Plus)
                    .size(ButtonSize::Compact)
                    .tooltip_with_action(t("New connection"), &NewConnection, cx)
                    .on_click(|_, window, cx| {
                        window.dispatch_action(NewConnection.boxed_clone(), cx)
                    }),
            )
            .action(
                IconButton::new("explorer-collapse", IconName::Minimize2)
                    .size(ButtonSize::Compact)
                    .tooltip(t("Collapse all"))
                    .on_click(cx.listener(|this, _, _, cx| this.collapse_all(cx))),
            )
            .action(
                IconButton::new("explorer-options", IconName::Ellipsis)
                    .size(ButtonSize::Compact)
                    .tooltip(t("View options"))
                    .on_click(move |event, window, cx| {
                        let weak = weak.clone();
                        deploy_context_menu(event.position(), window, cx, move |menu, _, cx| {
                            options_menu(menu, weak, cx)
                        });
                    }),
            )
    }

    pub(crate) fn render_filter(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let filtering = !self.options.query.is_empty();
        h_flex()
            .w_full()
            .flex_none()
            .px_2()
            .pb_2()
            .gap_1()
            .child(div().flex_1().min_w_0().child(self.filter.clone()))
            .when(filtering, |this| {
                this.child(
                    IconButton::new("explorer-filter-clear", IconName::Close)
                        .size(ButtonSize::Compact)
                        .tooltip_with_key(t("Clear filter"), "Esc")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.filter.update(cx, |input, cx| input.clear(cx))
                        })),
                )
            })
    }
}
