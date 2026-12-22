#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod keymap;
mod window;

use assets::Assets;
use gpui::Application;

fn startup_connection() -> Option<u32> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if let Some(value) = arg.strip_prefix("--connection=") {
            return value.parse().ok();
        }
        if arg == "--connection" {
            return args.next().and_then(|value| value.parse().ok());
        }
    }
    None
}

fn main() {
    if let Some(code) = session::db::tunnel::askpass_main() {
        std::process::exit(code);
    }
    let connection = startup_connection();
    let ready = updater::install::ready_marker(std::env::args());
    if cfg!(target_os = "linux")
        && let Some(appimage) = updater::install::appimage()
    {
        std::thread::spawn(move || {
            if let Err(error) = updater::desktop::integrate(&appimage, &linux_icons()) {
                eprintln!("cryo: could not add Cryo to the applications menu: {error}");
            }
        });
    }
    Application::new().with_assets(Assets).run(move |cx| {
        if let Err(error) = cx.text_system().add_fonts(Assets::fonts()) {
            eprintln!("cryo: failed to load the bundled fonts: {error:#}");
        }
        let (storage, storage_issue) = session::open_storage();
        theme::init(cx);
        let settings_issue = settings::init_with_storage(storage.clone(), cx);
        ui::init(cx);
        let issues = storage_issue
            .into_iter()
            .chain(settings_issue.map(|issue| issue.to_string()))
            .collect();
        session::init(storage, issues, cx);
        workspace::init(cx);

        auth::init(cx);
        explorer::init(cx);
        query_editor::init(cx);
        connection_dialog::init(cx);
        settings_ui::init(cx);
        command_palette::init(cx);
        search_panel::init(cx);
        history_panel::init(cx);
        saved_queries::init(cx);
        console::init(cx);
        table_structure::init(cx);
        compare::init(cx);
        transfer::init(cx);
        roles::init(cx);
        activity::init(cx);
        backup::init(cx);
        notebook::init(cx);
        schema_diagram::init(cx);
        onboarding::init(cx);
        notifications::init(cx);
        assistant::init(cx);

        keymap::init(cx);
        settings_ui::keymap::apply_saved(cx);
        #[cfg(target_os = "macos")]
        menus(cx);

        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        window::open_main_window(connection, ready, cx);
        cx.activate(true);
    });
}

#[cfg(target_os = "macos")]
fn menus(cx: &mut gpui::App) {
    use actions::workspace::{CheckForUpdates, OpenAbout, OpenSettings, Quit};
    use gpui::{Menu, MenuItem};
    use ui::t;
    cx.set_menus(vec![Menu {
        name: "Cryo".into(),
        items: vec![
            MenuItem::action(t("About Cryo"), OpenAbout),
            MenuItem::action(t("Check for Updates…"), CheckForUpdates),
            MenuItem::separator(),
            MenuItem::action(t("Settings…"), OpenSettings),
            MenuItem::separator(),
            MenuItem::action(t("Quit Cryo"), Quit),
        ],
    }]);
}

fn linux_icons() -> [(u32, &'static [u8]); 8] {
    macro_rules! icon {
        ($size:literal) => {
            (
                $size,
                include_bytes!(concat!(
                    "../../../assets/linux/hicolor/",
                    stringify!($size),
                    "x",
                    stringify!($size),
                    "/apps/dev.cryo.Cryo.png"
                ))
                .as_slice(),
            )
        };
    }
    [
        icon!(16),
        icon!(24),
        icon!(32),
        icon!(48),
        icon!(64),
        icon!(128),
        icon!(256),
        icon!(512),
    ]
}
