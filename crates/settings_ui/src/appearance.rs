use gpui::{Hsla, Stateful, transparent_black};
use settings::{AppearanceSettings, Density, Settings};
use theme::{Accent, Appearance, ThemeMeta, ThemePreview};
use ui::prelude::*;

use crate::{
    controls::{font_size_select, segmented, switch},
    row::SettingRow,
};

const GLASS_LEVELS: &[(&str, f32)] = &[("Subtle", 0.9), ("Medium", 0.82), ("Strong", 0.7)];

const DENSITIES: &[(&str, Density)] = &[
    ("Compact", Density::Compact),
    ("Comfortable", Density::Comfortable),
];

pub(crate) fn rows(settings: &Settings, cx: &App) -> Vec<SettingRow> {
    let appearance = &settings.appearance;
    let mut rows = base_rows(settings, cx);
    if appearance.follows_system() {
        rows.splice(2..2, system_theme_rows(cx));
    }
    if settings::glass_supported() {
        rows.push(
            SettingRow::new(
                "appearance.glass",
                t("Glass"),
                t("Show the desktop through the window background, blurred. Text stays sharp."),
                switch("glass", appearance.glass, |s| {
                    s.appearance.glass = !s.appearance.glass
                }),
            )
            .reset(|s| s.appearance.glass = AppearanceSettings::default().glass),
        );
        if appearance.glass {
            rows.push(
                SettingRow::new(
                    "appearance.glass_opacity",
                    t("Glass strength"),
                    t("How much of the desktop shows through."),
                    segmented(
                        "glass-opacity",
                        GLASS_LEVELS,
                        appearance.glass_opacity,
                        |s, opacity| s.appearance.glass_opacity = opacity,
                    ),
                )
                .reset(|s| {
                    s.appearance.glass_opacity = AppearanceSettings::default().glass_opacity
                }),
            );
        }
    }
    rows
}

pub fn language_select(id: &'static str, settings: &Settings) -> Select {
    let current = settings.appearance.language.clone();
    let system = i18n::LANGUAGES[i18n::language_index(i18n::system_language())].name;
    let label: SharedString = if current.is_empty() || current.as_ref() == "system" {
        format!("{} ({system})", t("System")).into()
    } else {
        i18n::LANGUAGES[i18n::language_index(&current)].name.into()
    };
    let system_option = SelectOption::new(format!("{} ({system})", t("System")))
        .selected(current.as_ref() == "system" || current.is_empty())
        .on_select(|_, cx| {
            Settings::update(cx, |s| {
                s.appearance.language = SharedString::new_static("system")
            })
        });
    Select::new(id, label)
        .icon(IconName::Globe)
        .size(ButtonSize::Compact)
        .options(
            std::iter::once(system_option).chain(i18n::LANGUAGES.into_iter().map(
                move |language| {
                    let selected = current.as_ref() == language.code;
                    SelectOption::new(language.name)
                        .selected(selected)
                        .on_select(move |_, cx| {
                            Settings::update(cx, |s| {
                                s.appearance.language = SharedString::new_static(language.code)
                            })
                        })
                },
            )),
        )
}

fn base_rows(settings: &Settings, cx: &App) -> Vec<SettingRow> {
    let appearance = &settings.appearance;
    vec![
        SettingRow::new(
            "appearance.language",
            t("Language"),
            t("Language of menus, buttons and messages. Your data is never translated."),
            language_select("settings-language", settings),
        )
        .reset(|s| s.appearance.language = AppearanceSettings::default().language),
        SettingRow::new(
            "appearance.theme",
            t("Theme"),
            t("Color scheme for every window."),
            theme_cards(&appearance.theme, cx),
        )
        .stacked()
        .reset(|s| s.appearance.theme = AppearanceSettings::default().theme),
        SettingRow::new(
            "appearance.accent",
            t("Accent color"),
            t("Focus rings, selections, primary buttons and the cursor."),
            accent_swatches(appearance.accent, cx),
        )
        .stacked()
        .reset(|s| s.appearance.accent = AppearanceSettings::default().accent),
        SettingRow::new(
            "appearance.ui_font_size",
            t("UI font size"),
            t("Text size for panels, menus and tabs."),
            font_size_select("ui-font-size", appearance.ui_font_size, |s, size| {
                s.appearance.ui_font_size = size
            }),
        )
        .reset(|s| s.appearance.ui_font_size = AppearanceSettings::default().ui_font_size),
        SettingRow::new(
            "appearance.mono_font_size",
            t("Editor font size"),
            t("Text size for the SQL editor, result grids and code blocks."),
            font_size_select("mono-font-size", appearance.mono_font_size, |s, size| {
                s.appearance.mono_font_size = size
            }),
        )
        .reset(|s| s.appearance.mono_font_size = AppearanceSettings::default().mono_font_size),
        SettingRow::new(
            "appearance.density",
            t("Density"),
            t("Row height and padding in trees, lists and grids."),
            segmented("density", DENSITIES, appearance.density, |s, density| {
                s.appearance.density = density
            }),
        )
        .reset(|s| s.appearance.density = AppearanceSettings::default().density),
        SettingRow::new(
            "appearance.show_status_bar",
            t("Show status bar"),
            t("Connection, cursor and notifications at the bottom of the window."),
            switch("show-status-bar", appearance.show_status_bar, |s| {
                s.appearance.show_status_bar = !s.appearance.show_status_bar
            }),
        )
        .reset(|s| s.appearance.show_status_bar = AppearanceSettings::default().show_status_bar),
    ]
}

pub fn theme_cards(current: &SharedString, cx: &App) -> Div {
    h_flex()
        .flex_wrap()
        .gap_3()
        .children(themes(cx).into_iter().enumerate().map(|(ix, meta)| {
            let selected = meta.name == *current;
            theme_card(ix, meta, selected, cx)
        }))
}

fn system_theme_rows(cx: &App) -> Vec<SettingRow> {
    vec![
        SettingRow::new(
            "appearance.light_theme",
            t("Light theme"),
            t("Used while the system is in light mode."),
            theme_select("light-theme", Appearance::Light, cx),
        )
        .reset(|s| s.appearance.light_theme = AppearanceSettings::default().light_theme),
        SettingRow::new(
            "appearance.dark_theme",
            t("Dark theme"),
            t("Used while the system is in dark mode."),
            theme_select("dark-theme", Appearance::Dark, cx),
        )
        .reset(|s| s.appearance.dark_theme = AppearanceSettings::default().dark_theme),
    ]
}

fn theme_select(id: &'static str, kind: Appearance, cx: &App) -> Select {
    let appearance = &Settings::get(cx).appearance;
    let current = match kind {
        Appearance::Light => appearance.light_theme.clone(),
        Appearance::Dark => appearance.dark_theme.clone(),
    };
    Select::new(id, current.clone())
        .size(ButtonSize::Compact)
        .options(
            theme::themes(cx)
                .into_iter()
                .filter(|meta| meta.appearance == kind)
                .map(|meta| {
                    let name = meta.name;
                    SelectOption::new(name.clone())
                        .selected(name == current)
                        .on_select(move |_, cx| {
                            let name = name.clone();
                            Settings::update(cx, |s| match kind {
                                Appearance::Light => s.appearance.light_theme = name,
                                Appearance::Dark => s.appearance.dark_theme = name,
                            })
                        })
                }),
        )
}

fn themes(cx: &App) -> Vec<ThemeMeta> {
    let mut themes = theme::themes(cx);
    let system = Settings::get(cx)
        .appearance
        .system_theme(Settings::system_appearance(cx));
    if let Some(meta) = themes
        .iter()
        .find(|meta| meta.name == *system)
        .or(themes.first())
        .cloned()
    {
        themes.push(ThemeMeta {
            name: theme::SYSTEM_THEME.into(),
            ..meta
        });
    }
    themes
}

fn theme_card(ix: usize, meta: ThemeMeta, selected: bool, cx: &App) -> Stateful<Div> {
    let colors = &cx.theme().colors;
    let name = meta.name.clone();
    let system = name == theme::SYSTEM_THEME;
    let title: SharedString = if system {
        t("System").into()
    } else {
        meta.name.clone()
    };
    let appearance: SharedString = match meta.appearance {
        _ if system => format!("{} / {}", t("Light"), t("Dark")).into(),
        Appearance::Dark => t("Dark").into(),
        Appearance::Light => t("Light").into(),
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
                    v_flex().child(Label::new(title).medium()).child(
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
}

fn preview(p: ThemePreview) -> Div {
    let line = |color: Hsla, width: f32| {
        div()
            .h(rems_from_px(4.))
            .w(rems_from_px(width))
            .rounded_full()
            .bg(color)
    };
    v_flex()
        .w(rems_from_px(188.))
        .h(rems_from_px(112.))
        .rounded_md()
        .overflow_hidden()
        .bg(p.background)
        .border_1()
        .border_color(p.border)
        .child(div().h(rems_from_px(3.)).w_full().bg(p.accent))
        .child(
            h_flex()
                .flex_1()
                .items_start()
                .child(
                    v_flex()
                        .w(rems_from_px(52.))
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
                            h_flex().justify_end().child(
                                div()
                                    .h(rems_from_px(10.))
                                    .w(rems_from_px(34.))
                                    .rounded_sm()
                                    .bg(p.accent),
                            ),
                        ),
                ),
        )
}

pub fn accent_swatches(current: Accent, cx: &App) -> Div {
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
                .size(rems_from_px(30.))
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
            Label::new(t(accent.label()))
                .size(LabelSize::XSmall)
                .color(if selected {
                    Color::Default
                } else {
                    Color::Muted
                }),
        )
        .on_click(move |_, _, cx| Settings::update(cx, |s| s.appearance.accent = accent))
}
