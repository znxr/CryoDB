use domain::NotificationLevel;
use gpui::{ClipboardItem, Hsla, Rgba, Stateful, transparent_black};
use settings::{Density, Settings};
use theme::{Accent, Appearance, ThemeMeta, ThemePreview};
use ui::prelude::*;

use crate::{
    controls::{segmented, switch},
    row::SettingRow,
};

const FONT_SIZES: &[(&str, f32)] = &[("12", 12.0), ("13", 13.0), ("14", 14.0), ("15", 15.0)];
const DENSITIES: &[(&str, Density)] = &[
    ("Compact", Density::Compact),
    ("Comfortable", Density::Comfortable),
];

pub(crate) fn rows(settings: &Settings, cx: &App) -> Vec<SettingRow> {
    let appearance = &settings.appearance;
    vec![
        SettingRow::new(
            "appearance.theme",
            "Theme",
            "Color scheme for every window. Applies instantly.",
            theme_cards(&appearance.theme, cx),
        )
        .stacked()
        .reset(|s| s.appearance.theme = settings::AppearanceSettings::default().theme),
        SettingRow::new(
            "appearance.accent",
            "Accent color",
            "Used for focus rings, selections, primary buttons and the cursor.",
            accent_swatches(appearance.accent, cx),
        )
        .stacked()
        .reset(|s| s.appearance.accent = Accent::default()),
        SettingRow::new(
            "appearance.ui_font_size",
            "UI font size",
            "Text size for panels, menus and tabs.",
            segmented(
                "ui-font-size",
                FONT_SIZES,
                appearance.ui_font_size,
                |s, size| s.appearance.ui_font_size = size,
            ),
        )
        .reset(|s| s.appearance.ui_font_size = 13.0),
        SettingRow::new(
            "appearance.mono_font_size",
            "Editor font size",
            "Text size for the SQL editor, result grids and code blocks.",
            segmented(
                "mono-font-size",
                FONT_SIZES,
                appearance.mono_font_size,
                |s, size| s.appearance.mono_font_size = size,
            ),
        )
        .reset(|s| s.appearance.mono_font_size = 13.0),
        SettingRow::new(
            "appearance.density",
            "Density",
            "Row height and padding in trees, lists and grids.",
            segmented("density", DENSITIES, appearance.density, |s, density| {
                s.appearance.density = density
            }),
        )
        .reset(|s| s.appearance.density = Density::default()),
        SettingRow::new(
            "appearance.show_status_bar",
            "Show status bar",
            "Connection, cursor and notification indicators at the bottom of the window.",
            switch("show-status-bar", appearance.show_status_bar, |s| {
                s.appearance.show_status_bar = !s.appearance.show_status_bar
            }),
        )
        .reset(|s| s.appearance.show_status_bar = true),
    ]
}

fn theme_cards(current: &SharedString, cx: &App) -> Div {
    h_flex()
        .flex_wrap()
        .gap_3()
        .children(theme::themes(cx).into_iter().enumerate().map(|(ix, meta)| {
            let selected = meta.name == *current;
            theme_card(ix, meta, selected, cx)
        }))
}

fn theme_card(ix: usize, meta: ThemeMeta, selected: bool, cx: &App) -> Stateful<Div> {
    let colors = &cx.theme().colors;
    let name = meta.name.clone();
    let menu_name = meta.name.clone();
    let appearance = match meta.appearance {
        Appearance::Dark => "Dark",
        Appearance::Light => "Light",
    };
    v_flex()
        .id(("theme-card", ix))
        .p_1()
        .gap_2()
        .rounded_lg()
        .border_2()
        .border_color(if selected {
            colors.accent
        } else {
            transparent_black()
        })
        .cursor_pointer()
        .hover(|style| style.bg(colors.element_hover))
        .child(preview(meta.preview))
        .child(
            h_flex()
                .px_1()
                .pb_1()
                .justify_between()
                .child(
                    v_flex()
                        .child(Label::new(meta.name.clone()).medium())
                        .child(
                            Label::new(appearance)
                                .size(LabelSize::XSmall)
                                .color(Color::Muted),
                        ),
                )
                .when(selected, |this| {
                    this.child(
                        Icon::new(IconName::CheckCircle)
                            .size(IconSize::Small)
                            .color(Color::Accent),
                    )
                }),
        )
        .on_click(move |_, _, cx| {
            let name = name.clone();
            Settings::update(cx, |s| s.appearance.theme = name);
        })
        .context_menu(move |menu, _, _| {
            let apply = menu_name.clone();
            let copy = menu_name.clone();
            let duplicate = menu_name.clone();
            menu.header(menu_name.clone())
                .entry("Apply theme", Some(IconName::Check), move |_, cx| {
                    let name = apply.clone();
                    Settings::update(cx, |s| s.appearance.theme = name);
                })
                .entry("Copy theme name", Some(IconName::Copy), move |_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy.to_string()));
                })
                .separator()
                .entry(
                    "Duplicate as custom theme…",
                    Some(IconName::Palette),
                    move |_, cx| {
                        session::notify(
                            cx,
                            NotificationLevel::Info,
                            "Custom themes arrive soon",
                            format!("{duplicate} will be the starting point for your own theme."),
                        );
                    },
                )
        })
}

fn preview(p: ThemePreview) -> Div {
    let line = |color: Hsla, width: f32| div().h(px(4.)).w(px(width)).rounded_full().bg(color);
    v_flex()
        .w(px(188.))
        .h(px(112.))
        .rounded_md()
        .overflow_hidden()
        .bg(p.background)
        .border_1()
        .border_color(p.border)
        .child(div().h(px(3.)).w_full().bg(p.accent))
        .child(
            h_flex()
                .flex_1()
                .items_start()
                .child(
                    v_flex()
                        .w(px(52.))
                        .h_full()
                        .p_1p5()
                        .gap_1p5()
                        .bg(p.surface)
                        .border_r_1()
                        .border_color(p.border)
                        .child(line(p.text_muted, 30.))
                        .child(line(p.accent, 24.))
                        .child(line(p.text_muted, 34.))
                        .child(line(p.text_muted, 20.))
                        .child(line(p.text_muted, 28.)),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .h_full()
                        .p_2()
                        .gap_1p5()
                        .child(
                            h_flex()
                                .gap_1()
                                .child(line(p.accent, 22.))
                                .child(line(p.text, 46.)),
                        )
                        .child(
                            h_flex()
                                .gap_1()
                                .child(line(p.text_muted, 30.))
                                .child(line(p.text, 26.)),
                        )
                        .child(
                            h_flex()
                                .gap_1()
                                .child(line(p.accent, 14.))
                                .child(line(p.text_muted, 52.)),
                        )
                        .child(h_flex().gap_1().child(line(p.text, 36.)))
                        .child(div().flex_1())
                        .child(
                            h_flex()
                                .justify_end()
                                .child(div().h(px(10.)).w(px(34.)).rounded_sm().bg(p.accent)),
                        ),
                ),
        )
}

fn accent_swatches(current: Accent, cx: &App) -> Div {
    let appearance = cx.theme().appearance;
    h_flex().gap_4().children(
        Accent::ALL
            .into_iter()
            .enumerate()
            .map(|(ix, accent)| swatch(ix, accent, accent == current, appearance, cx)),
    )
}

fn swatch(
    ix: usize,
    accent: Accent,
    selected: bool,
    appearance: Appearance,
    cx: &App,
) -> Stateful<Div> {
    let colors = &cx.theme().colors;
    let color = accent.swatch(appearance);
    v_flex()
        .id(("accent", ix))
        .items_center()
        .gap_1p5()
        .cursor_pointer()
        .child(
            h_flex()
                .size(px(30.))
                .justify_center()
                .rounded_full()
                .bg(color)
                .border_2()
                .border_color(if selected {
                    colors.text
                } else {
                    transparent_black()
                })
                .when(selected, |this| {
                    this.child(
                        Icon::new(IconName::Check)
                            .size(IconSize::Small)
                            .color(Color::OnAccent),
                    )
                }),
        )
        .child(
            Label::new(accent.label())
                .size(LabelSize::XSmall)
                .color(if selected {
                    Color::Default
                } else {
                    Color::Muted
                }),
        )
        .on_click(move |_, _, cx| Settings::update(cx, |s| s.appearance.accent = accent))
        .context_menu(move |menu, _, _| {
            menu.header(accent.label())
                .entry("Use this accent", Some(IconName::Check), move |_, cx| {
                    Settings::update(cx, |s| s.appearance.accent = accent)
                })
                .entry("Copy hex color", Some(IconName::Copy), move |_, cx| {
                    let hex = hex(color);
                    cx.write_to_clipboard(ClipboardItem::new_string(hex.clone()));
                    session::notify(
                        cx,
                        NotificationLevel::Info,
                        "Copied color",
                        format!("{} accent {hex} is on the clipboard.", accent.label()),
                    );
                })
        })
}

fn hex(color: Hsla) -> String {
    let rgba = Rgba::from(color);
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        channel(rgba.r),
        channel(rgba.g),
        channel(rgba.b)
    )
}
