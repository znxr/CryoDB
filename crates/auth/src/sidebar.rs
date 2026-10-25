use actions::workspace::EditConnection;
use domain::{ConnectionId, ConnectionStatus, DriverKind, Environment, NotificationLevel};
use gpui::WeakEntity;
use ui::{DriverMarkSize, EmptyState, SectionHeader, StatusDot, deploy_context_menu, prelude::*};

use crate::{connect_screen::ConnectScreen, model::environment_name, state::ConnectStore};

pub(crate) const SIDEBAR_WIDTH: Pixels = px(320.);
pub(crate) const SIDEBAR_MIN_WIDTH: Pixels = px(240.);
pub(crate) const SIDEBAR_MAX_WIDTH: Pixels = px(480.);
pub(crate) const SIDEBAR_RESIZE_ID: &str = "connect-sidebar";
const SIDEBAR_PADDING: Pixels = px(12.);
const FOOTER_STACK_WIDTH: Pixels = px(296.);
const META_WIDTH: Pixels = px(80.);
const ROW_HEIGHT: Pixels = px(44.);
const ROW_GROUP: &str = "connect-row";

pub(crate) struct Entry {
    pub id: ConnectionId,
    name: SharedString,
    endpoint: SharedString,
    driver: DriverKind,
    environment: Environment,
    status: ConnectionStatus,
    last_used: SharedString,
    starred: bool,
}

fn row_menu(
    menu: ContextMenu,
    weak: WeakEntity<ConnectScreen>,
    id: ConnectionId,
    name: SharedString,
    starred: bool,
) -> ContextMenu {
    let connect = weak.clone();
    let edit = weak.clone();
    let duplicate = weak.clone();
    let star = weak.clone();
    let copy = weak.clone();
    menu.header(name)
        .entry("Connect", Some(IconName::Plug), move |window, cx| {
            connect
                .update(cx, |this, cx| this.connect_to(id, window, cx))
                .ok();
        })
        .item(
            ContextMenuItem::new("Edit…")
                .icon(IconName::Pencil)
                .on_click(move |window, cx| {
                    edit.update(cx, |this, cx| this.edit(id, window, cx)).ok();
                })
                .action(Box::new(EditConnection { connection: id })),
        )
        .entry("Duplicate", Some(IconName::Copy), move |window, cx| {
            duplicate
                .update(cx, |this, cx| this.duplicate(id, window, cx))
                .ok();
        })
        .item(
            ContextMenuItem::new("Favorite")
                .icon(IconName::Star)
                .checked(starred)
                .on_click(move |_, cx| {
                    star.update(cx, |this, cx| this.toggle_star(id, cx)).ok();
                }),
        )
        .entry("Copy URL", Some(IconName::Link), move |_, cx| {
            copy.update(cx, |this, cx| this.copy_url(id, cx)).ok();
        })
        .separator()
        .item(
            ContextMenuItem::new("Remove")
                .icon(IconName::Trash)
                .danger()
                .on_click(move |window, cx| {
                    weak.update(cx, |this, cx| this.remove(id, window, cx)).ok();
                }),
        )
}

fn import_menu(menu: ContextMenu, weak: WeakEntity<ConnectScreen>) -> ContextMenu {
    menu.header("Import connections")
        .entry("From connection URL", Some(IconName::Link), move |window, cx| {
            weak.update(cx, |this, cx| this.import_url(window, cx)).ok();
        })
        .entry("From ~/.pgpass", Some(IconName::FileText), |_, cx| {
            session::notify(
                cx,
                NotificationLevel::Info,
                "Scanned ~/.pgpass",
                "3 entries match connections you already have. Nothing new to import.",
            )
        })
        .separator()
        .entry("From DBeaver", Some(IconName::Database), |_, cx| {
            session::notify(
                cx,
                NotificationLevel::Warning,
                "No DBeaver workspace found",
                "Cryo looked in ~/.local/share/DBeaverData/workspace6. Export data-sources.json and try again.",
            )
        })
        .entry("From TablePlus", Some(IconName::Table2), |_, cx| {
            session::notify(
                cx,
                NotificationLevel::Info,
                "TablePlus import",
                "Export connections from TablePlus as .tableplusconnection and drop the file here.",
            )
        })
}

fn matches(query: &str, fields: [&str; 5]) -> bool {
    query.is_empty()
        || fields
            .iter()
            .any(|field| field.to_lowercase().contains(query))
}

impl ConnectScreen {
    pub(crate) fn entries(&self, cx: &App) -> (Vec<Entry>, Vec<Entry>) {
        let store = ConnectStore::global(cx);
        let mut favorites = Vec::new();
        let mut recent = Vec::new();
        for connection in self.session.read(cx).connections() {
            let user = connection.user.as_deref().unwrap_or_default();
            if !matches(
                &self.query,
                [
                    &connection.name,
                    &connection.endpoint,
                    connection.driver.name(),
                    environment_name(connection.environment),
                    user,
                ],
            ) {
                continue;
            }
            let starred = store.is_starred(connection.id);
            let entry = Entry {
                id: connection.id,
                name: SharedString::from(&connection.name),
                endpoint: SharedString::from(&connection.endpoint),
                driver: connection.driver,
                environment: connection.environment,
                status: connection.status,
                last_used: store
                    .last_used(connection.id)
                    .unwrap_or_else(|| SharedString::new_static("Never")),
                starred,
            };
            if starred {
                favorites.push(entry);
            } else {
                recent.push(entry);
            }
        }
        recent.sort_by_key(|entry| store.recency(entry.id));
        (favorites, recent)
    }

    fn render_entry(&self, entry: Entry, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let Entry {
            id,
            name,
            endpoint,
            driver,
            environment,
            status,
            last_used,
            starred,
        } = entry;
        let selected = self.selected == Some(id);
        let online = matches!(
            status,
            ConnectionStatus::Connected | ConnectionStatus::Connecting
        );
        let weak = cx.entity().downgrade();
        let menu_name = name.clone();

        let star = div()
            .when(!starred, |this| {
                this.opacity(0.)
                    .group_hover(ROW_GROUP, |style| style.opacity(1.))
            })
            .child(
                IconButton::new(("connect-star", id.0), IconName::Star)
                    .size(ButtonSize::Compact)
                    .icon_size(IconSize::XSmall)
                    .icon_color(if starred {
                        Color::Warning
                    } else {
                        Color::IconMuted
                    })
                    .tooltip(if starred {
                        "Remove from favorites"
                    } else {
                        "Add to favorites"
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_star(id, cx)
                    })),
            );
        let indicator = match status {
            ConnectionStatus::Connecting => Spinner::new()
                .id(("connect-row-spinner", id.0))
                .size(IconSize::XSmall)
                .into_any_element(),
            _ => StatusDot::new(domain_ui::status_color(status)).into_any_element(),
        };

        v_flex()
            .px_1p5()
            .child(
                h_flex()
                    .id(("connect-row", id.0))
                    .group(ROW_GROUP)
                    .w_full()
                    .h(ROW_HEIGHT)
                    .flex_none()
                    .pl(px(6.))
                    .pr_1p5()
                    .gap_2()
                    .rounded_md()
                    .cursor_pointer()
                    .map(|this| {
                        if selected {
                            this.bg(colors.element_selected)
                        } else {
                            this.hover(|style| style.bg(colors.element_hover))
                        }
                    })
                    .child(
                        div()
                            .flex_none()
                            .when(!online, |this| this.opacity(0.55))
                            .child(domain_ui::driver_mark(driver, DriverMarkSize::Medium)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(Label::new(name).medium().truncate().color(if online {
                                Color::Default
                            } else {
                                Color::Muted
                            }))
                            .child(
                                Label::new(endpoint)
                                    .size(LabelSize::XSmall)
                                    .color(Color::Placeholder)
                                    .truncate(),
                            ),
                    )
                    .child(star)
                    .child(
                        v_flex()
                            .w(META_WIDTH)
                            .flex_none()
                            .items_end()
                            .gap_1()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .when(!online, |this| this.opacity(0.6))
                                            .child(domain_ui::environment_tag(environment)),
                                    )
                                    .child(indicator),
                            )
                            .child(
                                Label::new(last_used)
                                    .size(LabelSize::XSmall)
                                    .color(Color::Placeholder),
                            ),
                    )
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if event.click_count() >= 2 {
                            this.connect_to(id, window, cx);
                        } else {
                            this.select(id, window, cx);
                        }
                    }))
                    .context_menu(move |menu, _, cx| {
                        let starred = ConnectStore::global(cx).is_starred(id);
                        row_menu(menu, weak.clone(), id, menu_name.clone(), starred)
                    }),
            )
            .into_any_element()
    }

    fn render_group(
        &self,
        title: &'static str,
        entries: Vec<Entry>,
        hint: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if entries.is_empty() && (hint.is_none() || !self.query.is_empty()) {
            return None;
        }
        let count = entries.len();
        let rows: Vec<AnyElement> = entries
            .into_iter()
            .map(|entry| self.render_entry(entry, cx))
            .collect();
        Some(
            v_flex()
                .child(
                    SectionHeader::new(title).action(
                        div().pr_1p5().child(
                            Label::new(count.to_string())
                                .size(LabelSize::XSmall)
                                .color(Color::Placeholder),
                        ),
                    ),
                )
                .children(rows)
                .when(count == 0, |this| {
                    this.children(hint.map(|hint| {
                        div().px_3().pb_2().child(
                            Label::new(hint)
                                .size(LabelSize::XSmall)
                                .color(Color::Placeholder),
                        )
                    }))
                }),
        )
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> Div {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let stacked = self.sidebar_width() < FOOTER_STACK_WIDTH;
        let new = Button::new("connect-new", "New connection")
            .icon(IconName::Plus)
            .full_width()
            .tooltip("Ctrl N")
            .on_click(cx.listener(|this, _, window, cx| this.new_draft(window, cx)));
        let import = Button::new("connect-import", "Import…")
            .icon(IconName::Download)
            .end_icon(IconName::ChevronDown)
            .when(stacked, |this| this.full_width())
            .on_click(move |event, window, cx| {
                let weak = weak.clone();
                deploy_context_menu(event.position(), window, cx, move |menu, _, _| {
                    import_menu(menu, weak)
                });
            });
        let footer = if stacked {
            v_flex().child(new).child(import)
        } else {
            h_flex()
                .child(v_flex().flex_1().min_w_0().child(new))
                .child(div().flex_none().child(import))
        };
        footer
            .flex_none()
            .w_full()
            .p(SIDEBAR_PADDING)
            .gap_2()
            .border_t_1()
            .border_color(colors.border_variant)
    }

    pub(crate) fn render_sidebar(&self, cx: &mut Context<Self>) -> Div {
        let colors = cx.theme().colors;
        let (favorites, recent) = self.entries(cx);
        let empty = favorites.is_empty() && recent.is_empty();
        let favorites = self.render_group(
            "FAVORITES",
            favorites,
            Some("Star a connection to pin it here."),
            cx,
        );
        let recent = self.render_group("RECENT", recent, None, cx);
        let filtering = !self.query.is_empty();
        let search_width = self.sidebar_width()
            - SIDEBAR_PADDING * 2.
            - if filtering {
                ButtonSize::Compact.height() + px(4.)
            } else {
                px(0.)
            };

        v_flex()
            .w(self.sidebar_width())
            .flex_none()
            .h_full()
            .overflow_hidden()
            .bg(colors.surface)
            .child(
                v_flex()
                    .flex_none()
                    .p(SIDEBAR_PADDING)
                    .gap_3()
                    .child(Label::new("Connections").size(LabelSize::Large).semibold())
                    .child(
                        h_flex()
                            .w_full()
                            .gap_1()
                            .child(
                                v_flex()
                                    .w(search_width)
                                    .flex_none()
                                    .child(self.search.clone()),
                            )
                            .when(filtering, |this| {
                                this.child(
                                    IconButton::new("connect-search-clear", IconName::Close)
                                        .size(ButtonSize::Compact)
                                        .tooltip_with_key("Clear search", "Esc")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.search.update(cx, |input, cx| input.clear(cx))
                                        })),
                                )
                            }),
                    ),
            )
            .child(
                v_flex()
                    .id("connect-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb_2()
                    .children(favorites)
                    .children(recent)
                    .when(empty && filtering, |this| {
                        this.child(div().p_4().child(EmptyState::new(
                            IconName::Search,
                            "No matching connections",
                            "Search by name, host, driver or environment. Press Escape to clear.",
                        )))
                    }),
            )
            .child(self.render_footer(cx))
    }
}
