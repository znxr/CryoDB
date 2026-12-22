use gpui::{
    App, AppContext, Bounds, Focusable, Pixels, Point, Size, TitlebarOptions,
    WindowBackgroundAppearance, WindowBounds, WindowDecorations, WindowOptions, point, px, size,
};
use std::path::PathBuf;

use workspace::Workspace;

const APP_ID: &str = "dev.cryo.Cryo";
const TITLE: &str = "Cryo";
const TRAFFIC_LIGHT_POSITION: Point<Pixels> = point(px(14.), px(12.));
const DEFAULT_SIZE: Size<Pixels> = size(px(1440.), px(900.));
const MIN_SIZE: Size<Pixels> = size(px(960.), px(600.));
const SCREEN_MARGIN: Size<Pixels> = size(px(48.), px(120.));

pub fn open_main_window(connection: Option<u32>, ready: Option<PathBuf>, cx: &mut App) {
    let fitted = cx.primary_display().map_or(DEFAULT_SIZE, |display| {
        let screen = display.bounds().size;
        size(
            DEFAULT_SIZE
                .width
                .min(screen.width - SCREEN_MARGIN.width)
                .max(MIN_SIZE.width.min(screen.width)),
            DEFAULT_SIZE
                .height
                .min(screen.height - SCREEN_MARGIN.height)
                .max(MIN_SIZE.height.min(screen.height)),
        )
    });
    let bounds = Bounds::centered(None, fitted, cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(TITLE.into()),
            appears_transparent: true,
            traffic_light_position: cfg!(target_os = "macos").then_some(TRAFFIC_LIGHT_POSITION),
        }),
        window_min_size: Some(MIN_SIZE),
        window_background: WindowBackgroundAppearance::Opaque,
        window_decorations: Some(WindowDecorations::Client),
        app_id: Some(APP_ID.into()),
        ..Default::default()
    };

    let opened = cx.open_window(options, |window, cx| {
        window.set_window_title(TITLE);
        ui::apply_ui_scale(window, cx);
        if !cfg!(target_os = "linux") {
            window
                .observe_window_appearance(|window, cx| {
                    settings::Settings::system_appearance_changed(window.appearance(), cx)
                })
                .detach();
        }
        let workspace = cx.new(|cx| Workspace::new(window, cx));
        window.focus(&workspace.focus_handle(cx));
        workspace
    });

    let handle = match opened {
        Ok(handle) => handle,
        Err(error) => {
            eprintln!("cryo: failed to open the main window: {error:#}");
            cx.quit();
            return;
        }
    };

    let restored = handle.update(cx, |workspace, window, cx| {
        query_editor::open_default_documents(workspace, window, cx);
    });
    if let Err(error) = restored {
        eprintln!("cryo: failed to open the default documents: {error:#}");
    }
    if let Some(marker) = ready {
        let _ = handle.update(cx, |_, window, cx| {
            window.defer(cx, move |_, _| updater::install::mark_ready(&marker));
        });
    }
    if let Some(id) = connection {
        let _ = handle.update(cx, |_, window, cx| {
            window.defer(cx, move |window, cx| {
                window.dispatch_action(
                    Box::new(actions::workspace::ActivateConnection {
                        connection: domain::ConnectionId(id),
                    }),
                    cx,
                );
            });
        });
    }
}
