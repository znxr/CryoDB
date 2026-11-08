use gpui::{ClipboardItem, img};
use ui::{KeyValueRow, Tag, prelude::*};

use crate::item::SettingsItem;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const GPUI_VERSION: &str = "0.2.2";

const LICENSES: &[(&str, &str, &str)] = &[
    ("Geist", "OFL-1.1", "Interface typeface by Vercel"),
    (
        "Geist Mono",
        "OFL-1.1",
        "Editor and data typeface by Vercel",
    ),
    ("gpui", "Apache-2.0", "UI framework by Zed Industries"),
    (
        "Simple Icons",
        "CC0-1.0",
        "Database logos; trademarks belong to their owners",
    ),
    ("Lucide", "ISC", "Interface icons"),
    ("rust-embed", "MIT", "Bundled assets"),
    ("smallvec", "MIT OR Apache-2.0", "Inline vectors"),
];

pub(crate) fn matches(query: &str) -> bool {
    ["about", "version", "license", "cryo", "gpui", "build"]
        .iter()
        .any(|keyword| keyword.contains(query) || query.contains(keyword))
}

fn build_profile() -> &'static str {
    if cfg!(debug_assertions) {
        t("Debug")
    } else {
        t("Release")
    }
}

fn platform() -> String {
    format!("{} · {}", std::env::consts::OS, std::env::consts::ARCH)
}

pub(crate) fn render(cx: &mut Context<SettingsItem>) -> Div {
    let colors = cx.theme().colors;

    let identity = h_flex()
        .gap_4()
        .child(img("images/logo.png").size(rems_from_px(64.)).flex_none())
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(Label::new(t("Cryo")).size(LabelSize::Title).semibold())
                .child(
                    div()
                        .text_size(LabelSize::Small.px())
                        .text_color(colors.text_muted)
                        .child(t("Multi-driver database client.")),
                ),
        );

    let details = v_flex()
        .p_3()
        .gap_1p5()
        .rounded_md()
        .bg(colors.surface)
        .border_1()
        .border_color(colors.border_variant)
        .child(KeyValueRow::new(t("Version"), VERSION).mono())
        .child(KeyValueRow::new(t("Build"), build_profile()))
        .child(KeyValueRow::new("gpui", GPUI_VERSION).mono())
        .child(KeyValueRow::new(t("Platform"), platform()).mono());

    let copy = h_flex().child(
        Button::new("copy-version-info", t("Copy version info"))
            .icon(IconName::Copy)
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Outlined)
            .on_click(|_, _, cx| {
                let info = format!(
                    "Cryo {VERSION} ({})\ngpui {GPUI_VERSION}\n{}",
                    build_profile(),
                    platform()
                );
                cx.write_to_clipboard(ClipboardItem::new_string(info));
            }),
    );

    let licenses = v_flex()
        .gap_2()
        .child(Label::new(t("Open source licenses")).medium())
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
                            license_row(ix, name, license, t(about), cx)
                        }),
                ),
        );

    v_flex()
        .gap_6()
        .pt_2()
        .child(identity)
        .child(v_flex().gap_3().child(details).child(copy))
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
        .w_full()
        .px_3()
        .py_2()
        .gap_3()
        .when(ix > 0, |this| {
            this.border_t_1().border_color(colors.border_variant)
        })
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
}
