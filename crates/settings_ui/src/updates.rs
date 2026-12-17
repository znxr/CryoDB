use std::time::Duration;

use gpui::{App, AppContext, AsyncApp, Global};
use settings::Settings;
use ui::{t, tf};
use updater::{Check, Install, Release};

pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");
pub(crate) const DOWNLOAD_PAGE: &str = "https://cryo.znxr.dev";
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(5);
const READY_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Debug)]
pub(crate) enum Status {
    Idle,
    Checking,
    UpToDate,
    Unsupported,
    Available(Release),
    Downloading(String),
    Restarting(String),
    Failed(String),
}

impl Status {
    fn busy(&self) -> bool {
        matches!(
            self,
            Status::Checking | Status::Downloading(_) | Status::Restarting(_)
        )
    }
}

pub(crate) struct Updates {
    pub(crate) status: Status,
    pub(crate) install: Install,
}

impl Global for Updates {}

impl Updates {
    pub(crate) fn get(cx: &App) -> &Updates {
        cx.global::<Updates>()
    }
}

fn set(status: Status, cx: &mut App) {
    cx.global_mut::<Updates>().status = status;
    cx.refresh_windows();
}

pub(crate) fn init(cx: &mut App) {
    let install = updater::install::detect();
    let stale = install.clone();
    cx.background_spawn(async move { updater::install::clean_stale(&stale) })
        .detach();
    cx.set_global(Updates {
        status: Status::Idle,
        install,
    });
    if Settings::get(cx).updates.check_on_start {
        cx.spawn(async move |cx: &mut AsyncApp| {
            cx.background_executor().timer(FIRST_CHECK_DELAY).await;
            cx.update(|cx| check(false, cx)).ok();
        })
        .detach();
    }
}

pub(crate) fn check(announce: bool, cx: &mut App) {
    if Updates::get(cx).status.busy() {
        return;
    }
    set(Status::Checking, cx);
    let task = runtime::spawn_result(async {
        let http = updater::feed::client(VERSION)?;
        updater::feed::check(&http, VERSION).await
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = task
            .await
            .unwrap_or_else(|_| Err(String::from(t("The update check was cancelled."))));
        cx.update(|cx| finish_check(result, announce, cx)).ok();
    })
    .detach();
}

fn finish_check(result: Result<Check, String>, announce: bool, cx: &mut App) {
    match result {
        Ok(Check::Available(release)) => {
            if !announce {
                session::notify(
                    cx,
                    domain::NotificationLevel::Info,
                    tf("Cryo {} is available", &[&release.version]),
                    t("Install it from Settings › About."),
                );
            }
            set(Status::Available(release), cx);
        }
        Ok(Check::UpToDate) => set(Status::UpToDate, cx),
        Ok(Check::Unsupported) => set(Status::Unsupported, cx),
        Err(error) => set(
            if announce {
                Status::Failed(error)
            } else {
                Status::Idle
            },
            cx,
        ),
    }
}

pub(crate) fn install(cx: &mut App) {
    let updates = Updates::get(cx);
    let Status::Available(release) = updates.status.clone() else {
        return;
    };
    let target = updates.install.clone();
    if !target.can_update() {
        cx.open_url(DOWNLOAD_PAGE);
        return;
    }
    set(Status::Downloading(release.version.clone()), cx);
    let version = release.version.clone();
    let task = runtime::spawn_result(async move {
        let prepared = updater::install::prepare(&target)?;
        let http = updater::feed::client(VERSION)?;
        if let Err(error) =
            updater::download::download(&http, &release.artifact, &prepared.payload, |_, _| {})
                .await
        {
            prepared.discard();
            return Err(error);
        }
        Ok((prepared, target))
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let downloaded = task
            .await
            .unwrap_or_else(|_| Err(String::from(t("The download was cancelled."))));
        let (prepared, target) = match downloaded {
            Ok(done) => done,
            Err(error) => {
                cx.update(|cx| set(Status::Failed(error), cx)).ok();
                return;
            }
        };
        cx.update(|cx| set(Status::Restarting(version), cx)).ok();
        let applied = cx
            .background_executor()
            .spawn(async move {
                match target {
                    Install::WindowsSetup(_) => prepared.run_setup(),
                    _ => prepared.stage()?.launch(READY_TIMEOUT),
                }
            })
            .await;
        cx.update(|cx| match applied {
            Ok(()) => cx.quit(),
            Err(error) => set(Status::Failed(error), cx),
        })
        .ok();
    })
    .detach();
}
