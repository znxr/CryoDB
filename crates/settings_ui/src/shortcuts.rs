use std::rc::Rc;

use gpui::{AnyElement, ClipboardItem, Stateful};
use ui::{Kbd, key_binding_text, prelude::*};

use crate::{SettingsItem, keymap};

const ROW_HEIGHT: Rems = rems_from_px(44.);
const CONTEXT_WIDTH: Pixels = px(170.);
const KEYS_WIDTH: Pixels = px(150.);
const NAMESPACES: [&str; 5] = ["workspace", "query", "assistant", "grid", "menu"];

pub(crate) struct Shortcut {
    pub action: SharedString,
    pub name: SharedString,
    pub keys: SharedString,
    pub context: SharedString,
    pub raw_keys: String,
    pub contexts: Vec<Option<String>>,
    pub rebindable: bool,
    pub customized: bool,
    rank: usize,
    search: String,
}

impl Shortcut {
    pub(crate) fn matches(&self, query: &str) -> bool {
        query.is_empty() || self.search.contains(query)
    }
}

pub(crate) fn collect(cx: &App) -> Rc<[Shortcut]> {
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let bindings: Vec<_> = keymap.bindings().collect();
    let signature = |binding: &gpui::KeyBinding| {
        let keys = binding
            .keystrokes()
            .iter()
            .map(|keystroke| keystroke.inner().unparse())
            .collect::<Vec<_>>()
            .join(" ");
        let context = binding.predicate().map(|predicate| predicate.to_string());
        (keys, context)
    };
    let mut shortcuts: Vec<Shortcut> = Vec::new();
    for (ix, binding) in bindings.iter().enumerate() {
        if gpui::is_no_action(binding.action()) {
            continue;
        }
        let (raw_keys, raw_context) = signature(binding);
        if ui::is_shadowed(&bindings, ix) {
            continue;
        }
        let name = binding.action().name();
        let keys = key_binding_text(binding);
        let context = raw_context
            .clone()
            .map(|context| i18n::translate(&humanize(&context)))
            .unwrap_or_else(|| t("Global").to_string());
        if let Some(existing) = shortcuts
            .iter_mut()
            .find(|shortcut| shortcut.name.as_ref() == name && shortcut.keys == keys)
        {
            if !existing.contexts.contains(&raw_context) {
                existing.contexts.push(raw_context.clone());
                existing.context = format!("{}, {context}", existing.context).into();
                existing.search.push(' ');
                existing.search.push_str(&context.to_lowercase());
            }
            continue;
        }
        let (namespace, action) = name.split_once("::").unwrap_or(("", name));
        let english = humanize(action);
        let action = i18n::translate(&english);
        let rank = NAMESPACES
            .iter()
            .position(|known| *known == namespace)
            .unwrap_or(NAMESPACES.len());
        let search = format!("{action} {english} {name} {keys} {context}").to_lowercase();
        shortcuts.push(Shortcut {
            action: action.into(),
            name: SharedString::new_static(name),
            keys,
            context: context.into(),
            raw_keys,
            contexts: vec![raw_context],
            rebindable: keymap::can_rebind(name, cx),
            customized: false,
            rank,
            search,
        });
    }
    for shortcut in &mut shortcuts {
        shortcut.customized =
            keymap::customized(&shortcut.name, &shortcut.contexts, &shortcut.raw_keys, cx);
    }
    shortcuts.sort_by_key(|shortcut| shortcut.rank);
    shortcuts.into()
}

fn humanize(action: &str) -> String {
    let mut text = String::with_capacity(action.len() + 4);
    for (ix, ch) in action.chars().enumerate() {
        if ix > 0 && ch.is_uppercase() {
            text.push(' ');
        }
        text.push(ch);
    }
    text
}

pub(crate) fn header(cx: &App) -> Div {
    let colors = &cx.theme().colors;
    let column = |text: &'static str| {
        Label::new(text)
            .size(LabelSize::XSmall)
            .color(Color::Muted)
            .medium()
    };
    h_flex()
        .w_full()
        .flex_none()
        .h(rems_from_px(30.))
        .px_3()
        .gap_3()
        .bg(colors.grid_header)
        .border_b_1()
        .border_color(colors.border_variant)
        .child(
            div()
                .flex_1()
                .min_w(rems_from_px(140.))
                .child(column(t("Action"))),
        )
        .child(
            div()
                .w(CONTEXT_WIDTH)
                .flex_shrink()
                .min_w(rems_from_px(64.))
                .overflow_hidden()
                .child(column(t("Context"))),
        )
        .child(
            div()
                .w(KEYS_WIDTH)
                .flex_none()
                .child(column(t("Keystroke"))),
        )
}

pub(crate) fn render(
    id: SharedString,
    ix: usize,
    shortcut: &Shortcut,
    recording: bool,
    cx: &mut Context<SettingsItem>,
) -> Stateful<Div> {
    let colors = cx.theme().colors;
    let action = shortcut.action.clone();
    let name = shortcut.name.clone();
    let keys = shortcut.keys.clone();
    let rebindable = shortcut.rebindable;
    let customized = shortcut.customized;
    let item = cx.entity().downgrade();
    let keys_cell =
        if recording {
            div()
                .px_2()
                .py_0p5()
                .rounded_md()
                .border_1()
                .border_color(colors.accent)
                .child(
                    Label::new(t("Press keys… Esc cancels"))
                        .size(LabelSize::XSmall)
                        .color(Color::Accent),
                )
                .into_any_element()
        } else {
            h_flex()
                .id(SharedString::from(format!("{id}-keys")))
                .gap_1p5()
                .when(rebindable, |this| {
                    this.cursor_pointer()
                        .tooltip(ui::Tooltip::text(t("Click to change")))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.start_recording(ix, window, cx)
                        }))
                })
                .child(Kbd::new(shortcut.keys.clone()))
                .when(customized, |this| {
                    this.child(
                        Label::new(t("Custom"))
                            .size(LabelSize::XSmall)
                            .color(Color::Accent),
                    )
                })
                .into_any_element()
        };
    h_flex()
        .id(id.clone())
        .w_full()
        .flex_none()
        .h(ROW_HEIGHT)
        .px_3()
        .gap_3()
        .border_b_1()
        .border_color(colors.border_variant)
        .hover(|style| style.bg(colors.grid_row_hover))
        .child(
            v_flex()
                .flex_1()
                .min_w(rems_from_px(140.))
                .child(Label::new(shortcut.action.clone()).truncate())
                .child(
                    Label::new(shortcut.name.clone())
                        .size(LabelSize::XSmall)
                        .color(Color::Placeholder)
                        .mono()
                        .truncate(),
                ),
        )
        .child(
            div()
                .w(CONTEXT_WIDTH)
                .flex_shrink()
                .min_w(rems_from_px(64.))
                .overflow_hidden()
                .child(
                    Label::new(shortcut.context.clone())
                        .size(LabelSize::Small)
                        .color(Color::Muted)
                        .truncate(),
                ),
        )
        .child(h_flex().w(KEYS_WIDTH).flex_none().child(keys_cell))
        .context_menu(move |menu, _, _| {
            let copy_keys = keys.clone();
            let copy_name = name.clone();
            let change = item.clone();
            let reset = item.clone();
            let remove = item.clone();
            menu.header(action.clone())
                .item(
                    ContextMenuItem::new(t("Change shortcut…"))
                        .icon(IconName::Keyboard)
                        .disabled(!rebindable)
                        .on_click(move |window, cx| {
                            change
                                .update(cx, |this, cx| this.start_recording(ix, window, cx))
                                .ok();
                        }),
                )
                .item(
                    ContextMenuItem::new(t("Reset to default"))
                        .icon(IconName::RotateCcw)
                        .disabled(!customized)
                        .on_click(move |_, cx| {
                            reset
                                .update(cx, |this, cx| this.reset_shortcut(ix, cx))
                                .ok();
                        }),
                )
                .item(
                    ContextMenuItem::new(t("Remove shortcut"))
                        .icon(IconName::Trash)
                        .disabled(!rebindable)
                        .on_click(move |_, cx| {
                            remove
                                .update(cx, |this, cx| this.remove_shortcut(ix, cx))
                                .ok();
                        }),
                )
                .separator()
                .entry(t("Copy keystroke"), Some(IconName::Copy), move |_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_keys.to_string()))
                })
                .entry(t("Copy action name"), Some(IconName::Code), move |_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_name.to_string()))
                })
        })
}

pub(crate) fn render_rows(
    shortcuts: &[Shortcut],
    visible: &[usize],
    range: std::ops::Range<usize>,
    recording: Option<usize>,
    cx: &mut Context<SettingsItem>,
) -> Vec<AnyElement> {
    visible[range.start.min(visible.len())..range.end.min(visible.len())]
        .iter()
        .filter_map(|ix| shortcuts.get(*ix).map(|shortcut| (*ix, shortcut)))
        .map(|(ix, shortcut)| {
            render(
                SharedString::from(format!("shortcut-{ix}")),
                ix,
                shortcut,
                recording == Some(ix),
                cx,
            )
            .into_any_element()
        })
        .collect()
}
