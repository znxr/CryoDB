use gpui::{ElementId, SharedString};
use settings::Settings;
use ui::{Select, SelectOption, Switch, prelude::*};

pub(crate) fn switch(id: &'static str, on: bool, toggle: fn(&mut Settings)) -> Switch {
    Switch::new(id, on).on_click(move |_, _, cx| Settings::update(cx, toggle))
}

pub(crate) fn segmented<T: PartialEq + Copy + 'static>(
    id: &'static str,
    options: &'static [(&'static str, T)],
    current: T,
    apply: fn(&mut Settings, T),
) -> SegmentedControl {
    let selected = options
        .iter()
        .position(|(_, value)| *value == current)
        .unwrap_or(usize::MAX);
    options
        .iter()
        .fold(
            SegmentedControl::new(id).size(ButtonSize::Compact),
            |control, (label, _)| control.option(t(label), None),
        )
        .selected(selected)
        .on_select(move |ix, _, cx| {
            if let Some((_, value)) = options.get(ix) {
                let value = *value;
                Settings::update(cx, |settings| apply(settings, value));
            }
        })
}

pub(crate) fn select(
    id: impl Into<ElementId>,
    icon: IconName,
    current: SharedString,
    options: &'static [&'static str],
    apply: fn(&mut Settings, SharedString),
) -> Select {
    let missing = (!current.is_empty() && !options.contains(&current.as_ref())).then(|| {
        SelectOption::new(current.clone())
            .detail(t("Not available"))
            .selected(true)
    });
    Select::new(id, ui::translate(&current))
        .icon(icon)
        .size(ButtonSize::Compact)
        .options(missing.into_iter().chain(options.iter().map(|option| {
            let option = *option;
            SelectOption::new(t(option))
                .selected(current.as_ref() == option)
                .on_select(move |_, cx| {
                    Settings::update(cx, |settings| {
                        apply(settings, SharedString::new_static(option))
                    })
                })
        })))
}

pub(crate) fn font_size_select(
    id: &'static str,
    current: f32,
    apply: fn(&mut Settings, f32),
) -> Select {
    let min = f32::from(theme::MIN_FONT_SIZE).round() as u16;
    let max = f32::from(theme::MAX_FONT_SIZE).round() as u16;
    let default = f32::from(theme::DEFAULT_FONT_SIZE);
    Select::new(id, font_size_label(current))
        .icon(IconName::Type)
        .size(ButtonSize::Compact)
        .options((min..=max).map(|size| {
            let size = f32::from(size);
            let option = SelectOption::new(font_size_label(size));
            let option = if size == default {
                option.detail(t("Default"))
            } else {
                option
            };
            option
                .selected(size == current.round())
                .on_select(move |_, cx| Settings::update(cx, |settings| apply(settings, size)))
        }))
}

fn font_size_label(size: f32) -> SharedString {
    SharedString::from(format!("{} px", size.round()))
}
