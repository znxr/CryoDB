use gpui::{ElementId, SharedString};
use settings::Settings;
use ui::{Checkbox, Select, SelectOption, Switch, prelude::*};

pub(crate) fn switch(id: &'static str, on: bool, toggle: fn(&mut Settings)) -> Switch {
    Switch::new(id, on).on_click(move |_, _, cx| Settings::update(cx, toggle))
}

pub(crate) fn checkbox(
    id: &'static str,
    checked: bool,
    label: &'static str,
    toggle: fn(&mut Settings),
) -> Checkbox {
    Checkbox::new(id, checked)
        .label(label)
        .on_click(move |_, _, cx| Settings::update(cx, toggle))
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
            |control, (label, _)| control.option(*label, None),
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
            .detail("Not available")
            .selected(true)
    });
    Select::new(id, current.clone())
        .icon(icon)
        .size(ButtonSize::Compact)
        .options(missing.into_iter().chain(options.iter().map(|option| {
            let option = *option;
            SelectOption::new(option)
                .selected(current.as_ref() == option)
                .on_select(move |_, cx| {
                    Settings::update(cx, |settings| {
                        apply(settings, SharedString::new_static(option))
                    })
                })
        })))
}
