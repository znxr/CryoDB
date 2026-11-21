use engine::command_line::{self, CommandState};
use gpui::{ClipboardItem, img};
use settings::Settings;
use ui::{KeyValueRow, Switch, Tag, prelude::*};

use crate::item::SettingsItem;
use crate::updates::{self, DOWNLOAD_PAGE, Status, Updates, VERSION};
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
    [
        "about", "version", "license", "cryo", "gpui", "build", "command", "terminal", "cli", "mcp",
        "update",
    ]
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

impl SettingsItem {
    pub(crate) fn load_command(&mut self, cx: &mut Context<Self>) {
        if self.command.is_some() || self.command_busy {
            return;
        }
        self.command_busy = true;
        let task = cx.background_spawn(async move { command_line::state() });
        cx.spawn(async move |this, cx| {
            let state = task.await;
            this.update(cx, |this, cx| {
                this.command = Some(state);
                this.command_busy = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn change_command(&mut self, install: bool, cx: &mut Context<Self>) {
        if self.command_busy {
            return;
        }
        self.command_busy = true;
        self.command_error = None;
        cx.notify();
        let task = cx.background_spawn(async move {
            let result = if install {
                command_line::install().map(drop)
            } else {
                command_line::uninstall()
            };
            (result, command_line::state())
        });
        cx.spawn(async move |this, cx| {
            let (result, state) = task.await;
            this.update(cx, |this, cx| {
                this.command = Some(state);
                this.command_busy = false;
                this.command_error = result.err().map(SharedString::from);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

fn command_block(item: &SettingsItem, cx: &mut Context<SettingsItem>) -> Div {
    let colors = cx.theme().colors;
    let (summary, action): (String, Option<(bool, &'static str)>) = match &item.command {
        None => (String::from(t("Checking…")), None),
        Some(CommandState::Installed { path, on_path }) => (
            if *on_path {
                ui::tf("Installed at {}.", &[&path.display()])
            } else {
                ui::tf(
                    "Installed at {}, but that folder is not on PATH yet. Open a new terminal or add it to PATH.",
                    &[&path.display()],
                )
            },
            Some((false, t("Remove the command"))),
        ),
        Some(CommandState::Missing) => (
            String::from(t(
                "Not installed. Install it to use cryo from any terminal and from AI agents.",
            )),
            Some((true, t("Install the cryo command"))),
        ),
        Some(CommandState::Taken(path)) => (
            ui::tf(
                "{} belongs to another program, so Cryo leaves it alone.",
                &[&path.display()],
            ),
            None,
        ),
        Some(CommandState::Unavailable(reason)) => (ui::translate(reason), None),
    };
    let mut block = v_flex()
        .gap_2()
        .child(Label::new(t("Command line")).medium())
        .child(
            div()
                .text_size(LabelSize::Small.px())
                .text_color(colors.text_muted)
                .child(summary),
        );
    if let Some((install, label)) = action {
        block = block.child(
            h_flex().child(
                Button::new("command-line-action", label)
                    .icon(if install {
                        IconName::Download
                    } else {
                        IconName::Trash
                    })
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Outlined)
                    .disabled(item.command_busy)
                    .on_click(cx.listener(move |this, _, _, cx| this.change_command(install, cx))),
            ),
        );
    }
    if let Some(error) = &item.command_error {
        block = block.child(
            div()
                .text_size(LabelSize::Small.px())
                .text_color(colors.danger)
                .child(error.clone()),
        );
    }
    block.child(
        div()
            .text_size(LabelSize::XSmall.px())
            .text_color(colors.text_muted)
            .child(t(
                "cryo shell, cryo tui and cryo mcp (for AI agents) come with it.",
            )),
    )
}

fn small(text: impl Into<SharedString>, color: Hsla) -> Div {
    div()
        .text_size(LabelSize::Small.px())
        .text_color(color)
        .child(text.into())
}

fn update_block(cx: &mut Context<SettingsItem>) -> Div {
    let colors = cx.theme().colors;
    let updates = Updates::get(cx);
    let in_place = updates.install.can_update();
    let summary: String = match &updates.status {
        Status::Idle => ui::tf("You have Cryo {}.", &[&VERSION]),
        Status::Checking => String::from(t("Checking for updates…")),
        Status::UpToDate => ui::tf("Cryo {} is the latest version.", &[&VERSION]),
        Status::Unsupported => String::from(t("No updates are published for this system.")),
        Status::Available(release) => ui::tf("Cryo {} is available.", &[&release.version]),
        Status::Downloading(version) => ui::tf("Downloading Cryo {}…", &[version]),
        Status::Restarting(version) => ui::tf("Starting Cryo {}…", &[version]),
        Status::Failed(_) => String::from(t("The update did not go through.")),
    };
    let failure = match &updates.status {
        Status::Failed(error) => Some(error.clone()),
        _ => None,
    };
    let busy = matches!(
        updates.status,
        Status::Checking | Status::Downloading(_) | Status::Restarting(_)
    );
    let action = match &updates.status {
        Status::Available(_) if in_place => Button::new("update-install", t("Install and restart"))
            .icon(IconName::Download)
            .style(ButtonStyle::Filled)
            .on_click(|_, _, cx| updates::install(cx)),
        Status::Available(_) => Button::new("update-page", t("Open the download page"))
            .icon(IconName::ExternalLink)
            .style(ButtonStyle::Filled)
            .on_click(|_, _, cx| cx.open_url(DOWNLOAD_PAGE)),
        _ => Button::new("update-check", t("Check for updates"))
            .icon(IconName::Refresh)
            .style(ButtonStyle::Outlined)
            .disabled(busy)
            .on_click(|_, _, cx| updates::check(true, cx)),
    }
    .size(ButtonSize::Compact);
    let on_start = Settings::get(cx).updates.check_on_start;
    let mut block = v_flex()
        .gap_2()
        .child(Label::new(t("Updates")).medium())
        .child(small(summary, colors.text_muted));
    if let Some(error) = failure {
        block = block.child(small(error, colors.danger));
    }
    block
        .child(h_flex().child(action))
        .child(
            Switch::new("update-on-start", on_start)
                .label(t("Check for updates when Cryo starts"))
                .on_click(|_, _, cx| {
                    Settings::update(cx, |s| s.updates.check_on_start = !s.updates.check_on_start)
                }),
        )
}

pub(crate) fn render(item: &SettingsItem, cx: &mut Context<SettingsItem>) -> Div {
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
        .child(update_block(cx))
        .child(command_block(item, cx))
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
