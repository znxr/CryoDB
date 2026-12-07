use gpui::WeakEntity;
use ui::{ListItem, prelude::*};

use crate::{item::SettingsItem, section::Section};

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
                        .child(Label::new(t("Settings")).size(LabelSize::Large).semibold()),
                )
                .child(search.clone()),
        )
        .child(v_flex().px_1p5().gap_0p5().children(items))
}

fn item(
    ix: usize,
    section: Section,
    selected: Section,
    count: Option<usize>,
    weak: WeakEntity<SettingsItem>,
) -> ListItem {
    let dimmed = count == Some(0);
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
            weak.update(cx, |this, cx| this.select(section, window, cx))
                .ok();
        })
}
