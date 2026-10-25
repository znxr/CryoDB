use gpui::{ClipboardItem, WeakEntity};
use ui::{ListItem, prelude::*};

use crate::{item::SettingsItem, section::Section, sections};

pub(crate) fn render(
    selected: Section,
    counts: Option<&[usize]>,
    search: &Entity<TextInput>,
    cx: &mut Context<SettingsItem>,
) -> Div {
    let colors = cx.theme().colors;
    let weak = cx.entity().downgrade();
    let items = Section::ALL
        .into_iter()
        .enumerate()
        .map(|(ix, section)| {
            let count = counts.and_then(|counts| counts.get(ix).copied());
            item(ix, section, selected, count, weak.clone())
        })
        .collect::<Vec<_>>();

    v_flex()
        .w(px(240.))
        .flex_none()
        .h_full()
        .bg(colors.surface)
        .border_r_1()
        .border_color(colors.border_variant)
        .child(
            v_flex()
                .p_3()
                .gap_3()
                .child(
                    h_flex()
                        .gap_2()
                        .child(Icon::new(IconName::Settings).color(Color::Muted))
                        .child(Label::new("Settings").size(LabelSize::Large).semibold()),
                )
                .child(search.clone()),
        )
        .child(v_flex().px_1p5().gap_0p5().children(items))
        .child(div().flex_1())
        .child(
            h_flex().p_3().child(
                Label::new("Changes apply immediately.")
                    .size(LabelSize::XSmall)
                    .color(Color::Placeholder),
            ),
        )
}

fn item(
    ix: usize,
    section: Section,
    selected: Section,
    count: Option<usize>,
    weak: WeakEntity<SettingsItem>,
) -> ListItem {
    let dimmed = count == Some(0);
    let open = weak.clone();
    let menu_weak = weak.clone();
    ListItem::new(("settings-nav", ix))
        .selected(count.is_none() && section == selected)
        .start_slot(Icon::new(section.icon()).color(if dimmed {
            Color::Disabled
        } else {
            Color::Muted
        }))
        .child(Label::new(section.label()).color(if dimmed {
            Color::Disabled
        } else {
            Color::Default
        }))
        .when_some(count.filter(|count| *count > 0), |this, count| {
            this.end_slot(CountBadge::new(count).color(Color::Muted))
        })
        .on_click(move |_, window, cx| {
            open.update(cx, |this, cx| this.select(section, window, cx))
                .ok();
        })
        .context_menu(move |menu, _, _| {
            let open = menu_weak.clone();
            let menu = menu.header(section.label()).entry(
                "Open section",
                Some(section.icon()),
                move |window, cx| {
                    open.update(cx, |this, cx| this.select(section, window, cx))
                        .ok();
                },
            );
            let menu = if section.resettable() {
                menu.entry(
                    "Reset to defaults",
                    Some(IconName::RotateCcw),
                    move |_, cx| sections::reset(section, cx),
                )
            } else {
                menu
            };
            menu.separator().entry(
                "Copy link to section",
                Some(IconName::Link),
                move |_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(format!(
                        "cryo://settings/{}",
                        section.key()
                    )))
                },
            )
        })
}
