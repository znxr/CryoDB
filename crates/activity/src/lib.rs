mod item;

pub use item::ActivityItem;

use actions::workspace::ServerActivity;
use gpui::App;
use session::{Session, activity::supports_activity};
use workspace::Workspace;

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, window, _cx| {
        if window.is_none() {
            return;
        }
        workspace.register_action(|workspace, action: &ServerActivity, window, cx| {
            let session = Session::global(cx).read(cx);
            let Some(connection) = action.connection.or_else(|| session.active_id()) else {
                return;
            };
            let Some(driver) = session.connection(connection).map(|found| found.driver) else {
                return;
            };
            if !supports_activity(driver) {
                session::notify(
                    cx,
                    domain::NotificationLevel::Info,
                    ui::t("Server activity"),
                    ui::tf(
                        "{} has no sessions to watch from here.",
                        &[&driver.info().name],
                    ),
                );
                return;
            }
            workspace.open_or_activate(ActivityItem::key(connection), window, cx, move |_, cx| {
                ActivityItem::new(connection, driver, cx)
            });
        });
    })
    .detach();
}
