use std::rc::Rc;

use domain::NotificationLevel;
use gpui::{AnyElement, ClipboardItem, Stateful};
use ui::{Kbd, key_binding_text, prelude::*};

pub(crate) const ROW_HEIGHT: Pixels = px(44.);
const NAMESPACES: [&str; 5] = ["workspace", "query", "assistant", "grid", "menu"];

pub(crate) struct Shortcut {
    pub action: SharedString,
    pub name: SharedString,
    pub keys: SharedString,
    pub context: SharedString,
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
    let mut shortcuts: Vec<Shortcut> = Vec::new();
    for binding in keymap.bindings() {
        let name = binding.action().name();
        let keys = key_binding_text(binding);
        let context = binding
            .predicate()
            .map(|predicate| predicate.to_string())
            .unwrap_or_else(|| "Global".to_string());
        if let Some(existing) = shortcuts
            .iter_mut()
            .find(|shortcut| shortcut.name.as_ref() == name && shortcut.keys == keys)
        {
            if !existing.context.split(", ").any(|known| known == context) {
                existing.context = format!("{}, {context}", existing.context).into();
                existing.search.push(' ');
                existing.search.push_str(&context.to_lowercase());
            }
            continue;
        }
        let (namespace, action) = name.split_once("::").unwrap_or(("", name));
        let action = humanize(action);
        let rank = NAMESPACES
            .iter()
            .position(|known| *known == namespace)
            .unwrap_or(NAMESPACES.len());
        let search = format!("{action} {name} {keys} {context}").to_lowercase();
        shortcuts.push(Shortcut {
            action: action.into(),
            name: SharedString::new_static(name),
            keys,
            context: context.into(),
            rank,
            search,
        });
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
        .h(px(30.))
        .px_3()
        .gap_3()
        .bg(colors.grid_header)
        .border_b_1()
        .border_color(colors.border_variant)
        .child(div().flex_1().min_w_0().child(column("ACTION")))
        .child(div().w(px(170.)).flex_none().child(column("CONTEXT")))
        .child(div().w(px(150.)).flex_none().child(column("KEYSTROKE")))
        .child(div().w(px(76.)).flex_none())
}

pub(crate) fn render(id: SharedString, shortcut: &Shortcut, cx: &App) -> Stateful<Div> {
    let colors = &cx.theme().colors;
    let action = shortcut.action.clone();
    let name = shortcut.name.clone();
    let keys = shortcut.keys.clone();
    let rebind_action = shortcut.action.clone();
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
                .min_w_0()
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
            div().w(px(170.)).flex_none().child(
                Label::new(shortcut.context.clone())
                    .size(LabelSize::Small)
                    .color(Color::Muted)
                    .truncate(),
            ),
        )
        .child(
            h_flex()
                .w(px(150.))
                .flex_none()
                .child(Kbd::new(shortcut.keys.clone())),
        )
        .child(
            h_flex().w(px(76.)).flex_none().justify_end().child(
                Button::new(SharedString::from(format!("{id}-rebind")), "Rebind")
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Outlined)
                    .on_click(move |_, _, cx| rebind(&rebind_action, cx)),
            ),
        )
        .context_menu(move |menu, _, _| {
            let rebind_action = action.clone();
            let copy_keys = keys.clone();
            let copy_name = name.clone();
            let reset_action = action.clone();
            menu.header(action.clone())
                .entry("Rebind…", Some(IconName::Keyboard), move |_, cx| {
                    rebind(&rebind_action, cx)
                })
                .entry("Copy keystroke", Some(IconName::Copy), move |_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_keys.to_string()))
                })
                .entry("Copy action name", Some(IconName::Code), move |_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_name.to_string()))
                })
                .separator()
                .entry(
                    "Reset to default",
                    Some(IconName::RotateCcw),
                    move |_, cx| {
                        session::notify(
                            cx,
                            NotificationLevel::Info,
                            "Shortcut unchanged",
                            format!("{reset_action} already uses its default keystroke."),
                        )
                    },
                )
        })
}

pub(crate) fn render_rows(
    shortcuts: &[Shortcut],
    visible: &[usize],
    range: std::ops::Range<usize>,
    cx: &App,
) -> Vec<AnyElement> {
    visible[range.start.min(visible.len())..range.end.min(visible.len())]
        .iter()
        .filter_map(|ix| shortcuts.get(*ix).map(|shortcut| (*ix, shortcut)))
        .map(|(ix, shortcut)| {
            render(SharedString::from(format!("shortcut-{ix}")), shortcut, cx).into_any_element()
        })
        .collect()
}

fn rebind(action: &SharedString, cx: &mut App) {
    session::notify(
        cx,
        NotificationLevel::Info,
        "Recording shortcuts arrives soon",
        format!("Rebinding {action} will be available in a future Cryo build."),
    );
}
