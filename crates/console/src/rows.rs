use std::ops::Range;

use actions::workspace::OpenSql;
use domain::{ConsoleLevel, ConsoleLine};
use gpui::{Action, WeakEntity};
use ui::{Tag, prelude::*};

use crate::{
    filter::LevelFilter,
    item::{ConsoleItem, line_text},
};

const TIME: Pixels = px(96.);
const LEVEL: Pixels = px(58.);
const LEVEL_ROW: Pixels = px(20.);
const BADGE: Pixels = px(50.);
const SOURCE: Pixels = px(150.);
const DURATION: Pixels = px(72.);

fn copy(text: SharedString, what: &'static str) -> impl Fn(&mut Window, &mut App) + 'static {
    move |_, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_string()));
        session::notify(
            cx,
            domain::NotificationLevel::Success,
            format!("{what} copied"),
            text.chars().take(80).collect::<String>(),
        );
    }
}

impl ConsoleItem {
    fn row_menu(
        &self,
        line: &ConsoleLine,
        weak: WeakEntity<Self>,
        cx: &App,
    ) -> impl Fn(ContextMenu, &mut Window, &mut Context<ContextMenu>) -> ContextMenu + 'static {
        let full = SharedString::from(line_text(line));
        let message = SharedString::from(line.message.to_string());
        let source = SharedString::from(line.source.to_string());
        let level = line.level;
        let filter = LevelFilter::for_level(level);
        let open = (level == ConsoleLevel::Query).then(|| OpenSql {
            connection: self.connection_by_name(&line.source, cx),
            title: SharedString::from("console.sql"),
            sql: message.clone(),
        });
        move |menu, _, _| {
            let menu = menu
                .header(format!("{} · {}", level.label(), source))
                .entry(
                    "Copy line",
                    Some(IconName::Copy),
                    copy(full.clone(), "Line"),
                )
                .entry(
                    "Copy message",
                    Some(IconName::Copy),
                    copy(message.clone(), "Message"),
                );
            let menu = match &open {
                Some(open) => menu.action(
                    "Open in editor",
                    Some(IconName::FilePlus),
                    open.boxed_clone(),
                ),
                None => menu,
            };
            let by_source = {
                let weak = weak.clone();
                let source = source.clone();
                move |_: &mut Window, cx: &mut App| {
                    let source = source.clone();
                    weak.update(cx, |this, cx| this.set_source(Some(source), cx))
                        .ok();
                }
            };
            let by_level = {
                let weak = weak.clone();
                move |_: &mut Window, cx: &mut App| {
                    weak.update(cx, |this, cx| this.set_level(filter, cx)).ok();
                }
            };
            let reset = {
                let weak = weak.clone();
                move |_: &mut Window, cx: &mut App| {
                    weak.update(cx, |this, cx| this.clear_filters(cx)).ok();
                }
            };
            menu.separator()
                .entry(
                    format!("Filter by source: {source}"),
                    Some(IconName::Filter),
                    by_source,
                )
                .entry(
                    format!("Filter by level: {}", filter.label()),
                    Some(IconName::ListFilter),
                    by_level,
                )
                .entry("Clear filters", Some(IconName::Close), reset)
        }
    }

    pub(crate) fn render_rows(
        &self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme();
        let colors = theme.colors;
        let syntax = theme.syntax;
        let wrap = self.wrap;
        let weak = cx.entity().downgrade();
        let height = if wrap { px(42.) } else { px(24.) };
        let store = self.store.clone();
        let lines = store.read(cx).lines();
        let mut rows = Vec::with_capacity(range.len());
        for vix in range {
            let Some(line) = self.visible.get(vix).and_then(|ix| lines.get(*ix)) else {
                continue;
            };
            let Some(store_ix) = self.visible.get(vix).copied() else {
                continue;
            };
            let selected = self.selected == Some(store_ix);
            let level_color = domain_ui::console_level_color(line.level);
            let flat: SharedString = if line.message.contains('\n') {
                SharedString::from(
                    line.message
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                )
            } else {
                SharedString::from(line.message.to_string())
            };
            let message = if line.level == ConsoleLevel::Query {
                let highlighted = syntax::highlight_line(&flat);
                div()
                    .text_color(syntax.identifier)
                    .child(syntax::styled_line(&highlighted, &syntax))
                    .into_any_element()
            } else {
                div()
                    .text_color(match line.level {
                        ConsoleLevel::Error => colors.danger,
                        ConsoleLevel::Warning => colors.warning,
                        ConsoleLevel::Debug => colors.text_muted,
                        _ => colors.text,
                    })
                    .child(flat)
                    .into_any_element()
            };
            let menu = self.row_menu(line, weak.clone(), cx);
            let row = h_flex()
                .id(("console-row", store_ix))
                .w_full()
                .h(height)
                .px_3()
                .gap_3()
                .items_start()
                .pt(px(4.))
                .text_size(px(12.))
                .border_l_2()
                .border_color(if selected {
                    colors.border_focused
                } else {
                    gpui::transparent_black()
                })
                .when(selected, |this| this.bg(colors.grid_row_selected))
                .when(!selected && vix % 2 == 1, |this| {
                    this.bg(colors.grid_row_alt)
                })
                .hover(|this| this.bg(colors.grid_row_hover))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.selected = if this.selected == Some(store_ix) {
                        None
                    } else {
                        Some(store_ix)
                    };
                    cx.notify();
                }))
                .context_menu(menu)
                .child(
                    div()
                        .w(TIME)
                        .flex_none()
                        .text_color(colors.text_placeholder)
                        .child(SharedString::from(line.time.to_string())),
                )
                .child(
                    h_flex()
                        .w(LEVEL)
                        .h(LEVEL_ROW)
                        .flex_none()
                        .justify_center()
                        .child(Tag::new(line.level.label()).color(level_color).width(BADGE)),
                )
                .child(
                    div()
                        .w(SOURCE)
                        .flex_none()
                        .ellipsis()
                        .text_color(colors.text_muted)
                        .child(SharedString::from(line.source.to_string())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .map(|this| {
                            if wrap {
                                this.line_clamp(2).h(px(34.))
                            } else {
                                this.ellipsis()
                            }
                        })
                        .child(message),
                )
                .child(
                    div()
                        .w(DURATION)
                        .flex_none()
                        .text_right()
                        .text_color(match line.duration_ms {
                            Some(ms) if ms >= 1000 => colors.warning,
                            _ => colors.text_muted,
                        })
                        .child(SharedString::from(
                            line.duration_ms
                                .map(|ms| format!("{ms} ms"))
                                .unwrap_or_default(),
                        )),
                );
            rows.push(row.into_any_element());
        }
        rows
    }
}
