use domain::NotificationLevel;
use gpui::{ClipboardItem, img};
use ui::{KeyValueRow, Tag, prelude::*};

use crate::item::SettingsItem;

pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");
const GPUI_VERSION: &str = "0.2.2";
const CHANNEL: &str = "Preview";

const LICENSES: &[(&str, &str, &str)] = &[
    (
        "Geist",
        "OFL-1.1",
        "Interface typeface by Vercel, designed with Basement Studio",
    ),
    (
        "Geist Mono",
        "OFL-1.1",
        "Editor and data typeface by Vercel, designed with Basement Studio",
    ),
    ("gpui", "Apache-2.0", "UI framework by Zed Industries"),
    (
        "Simple Icons",
        "CC0-1.0",
        "Database brand logos; trademarks belong to their owners",
    ),
    ("Lucide icons", "ISC", "Interface icon style"),
    ("rust-embed", "MIT", "Bundled assets"),
    ("smallvec", "MIT OR Apache-2.0", "Inline vectors"),
    ("anyhow", "MIT OR Apache-2.0", "Error handling"),
];

const LINKS: &[(&str, IconName, &str)] = &[
    (
        "Documentation",
        IconName::FileText,
        "The Cryo handbook ships with the first public build.",
    ),
    (
        "Release notes",
        IconName::Star,
        "Cryo 0.1.0 is the first preview. Notes arrive with 0.2.",
    ),
    (
        "Report an issue",
        IconName::AlertCircle,
        "Issue reporting opens once the public tracker is live.",
    ),
];

pub(crate) fn matches(query: &str) -> bool {
    [
        "about", "version", "update", "license", "cryo", "gpui", "build", "channel",
    ]
    .iter()
    .any(|keyword| keyword.contains(query) || query.contains(keyword))
}

pub(crate) fn render(checking: bool, cx: &mut Context<SettingsItem>) -> Div {
    let colors = cx.theme().colors;
    let build = if cfg!(debug_assertions) {
        "Debug"
    } else {
        "Release"
    };
    let platform = format!("{} · {}", std::env::consts::OS, std::env::consts::ARCH);

    let identity = h_flex()
        .gap_4()
        .child(img("images/logo.png").size(px(64.)).flex_none())
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(Label::new("Cryo").size(LabelSize::Title).semibold())
                .child(
                    div()
                        .text_size(LabelSize::Small.px())
                        .text_color(colors.text_muted)
                        .child("A calm, multi-driver database client."),
                )
                .child(
                    h_flex()
                        .gap_1p5()
                        .child(Tag::new(format!("v{VERSION}")).color(Color::Accent))
                        .child(Tag::new(format!("{CHANNEL} channel"))),
                ),
        );

    let update_button = if checking {
        Button::new("check-updates", "Checking…")
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Filled)
            .disabled(true)
            .into_any_element()
    } else {
        Button::new("check-updates", "Check for updates")
            .icon(IconName::RefreshCcw)
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Filled)
            .on_click(cx.listener(|this, _, _, cx| this.check_for_updates(cx)))
            .into_any_element()
    };

    let details = v_flex()
        .id("about-details")
        .p_3()
        .gap_1p5()
        .rounded_md()
        .bg(colors.surface)
        .border_1()
        .border_color(colors.border_variant)
        .child(KeyValueRow::new("Version", VERSION).mono())
        .child(KeyValueRow::new("Channel", CHANNEL))
        .child(KeyValueRow::new("Build", format!("{build} · 2026.10.24")).mono())
        .child(KeyValueRow::new("gpui", GPUI_VERSION).mono())
        .child(KeyValueRow::new("Platform", platform.clone()).mono())
        .context_menu(move |menu, _, _| {
            let info =
                format!("Cryo {VERSION} ({CHANNEL}, {build})\ngpui {GPUI_VERSION}\n{platform}");
            menu.header("Build information").entry(
                "Copy version info",
                Some(IconName::Copy),
                move |_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(info.clone()));
                    session::notify(
                        cx,
                        NotificationLevel::Info,
                        "Copied version info",
                        "Paste it into your bug report.",
                    );
                },
            )
        });

    let actions = h_flex()
        .gap_2()
        .flex_wrap()
        .child(
            h_flex()
                .gap_2()
                .child(update_button)
                .when(checking, |this| {
                    this.child(
                        Spinner::new()
                            .id("update-spinner")
                            .size(IconSize::Small)
                            .color(Color::Accent),
                    )
                }),
        )
        .children(LINKS.iter().enumerate().map(|(ix, (label, icon, body))| {
            let label = *label;
            let body = *body;
            Button::new(("about-link", ix), label)
                .icon(*icon)
                .end_icon(IconName::ExternalLink)
                .size(ButtonSize::Compact)
                .style(ButtonStyle::Ghost)
                .on_click(move |_, _, cx| {
                    session::notify(cx, NotificationLevel::Info, label, body);
                })
        }));

    let licenses = v_flex()
        .gap_2()
        .child(Label::new("Open source licenses").medium())
        .child(
            v_flex()
                .rounded_md()
                .border_1()
                .border_color(colors.border_variant)
                .overflow_hidden()
                .children(
                    LICENSES
                        .iter()
                        .enumerate()
                        .map(|(ix, (name, license, about))| {
                            license_row(ix, name, license, about, cx)
                        }),
                ),
        );

    v_flex()
        .gap_6()
        .pt_2()
        .child(identity)
        .child(actions)
        .child(details)
        .child(licenses)
}

fn license_row(
    ix: usize,
    name: &'static str,
    license: &'static str,
    about: &'static str,
    cx: &App,
) -> impl IntoElement + use<> {
    let colors = &cx.theme().colors;
    h_flex()
        .id(("license", ix))
        .w_full()
        .px_3()
        .py_2()
        .gap_3()
        .when(ix > 0, |this| {
            this.border_t_1().border_color(colors.border_variant)
        })
        .hover(|style| style.bg(colors.element_hover))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(Label::new(name).size(LabelSize::Small).medium())
                .child(
                    div()
                        .text_size(LabelSize::XSmall.px())
                        .text_color(colors.text_muted)
                        .child(about),
                ),
        )
        .child(div().flex_none().child(Tag::new(license)))
        .context_menu(move |menu, _, _| {
            menu.header(name)
                .entry(
                    "View license text",
                    Some(IconName::FileText),
                    move |_, cx| {
                        session::notify(
                            cx,
                            NotificationLevel::Info,
                            format!("{name} · {license}"),
                            "Full license texts are bundled with release builds.",
                        )
                    },
                )
                .entry("Copy license", Some(IconName::Copy), move |_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(format!("{name}: {license}")))
                })
        })
}
