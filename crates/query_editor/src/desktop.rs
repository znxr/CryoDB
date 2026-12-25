use ui::prelude::*;

#[cfg(target_os = "linux")]
pub(crate) fn notify(title: String, body: String, cx: &App) {
    use ashpd::zbus;
    use std::collections::HashMap;
    cx.background_spawn(async move {
        let hints = HashMap::from([("desktop-entry", zbus::zvariant::Value::from("cryo"))]);
        let sent = async {
            zbus::Connection::session()
                .await?
                .call_method(
                    Some("org.freedesktop.Notifications"),
                    "/org/freedesktop/Notifications",
                    Some("org.freedesktop.Notifications"),
                    "Notify",
                    &(
                        "Cryo",
                        0u32,
                        "cryo",
                        title,
                        body,
                        Vec::<&str>::new(),
                        hints,
                        -1i32,
                    ),
                )
                .await
        };
        if let Err(error) = sent.await {
            eprintln!("cryo: could not show a desktop notification: {error}");
        }
    })
    .detach();
}

#[cfg(target_os = "macos")]
pub(crate) fn notify(title: String, body: String, cx: &App) {
    cx.background_spawn(async move {
        let sent = std::process::Command::new("/usr/bin/osascript")
            .args([
                "-e",
                "on run argv",
                "-e",
                "display notification (item 2 of argv) with title (item 1 of argv)",
                "-e",
                "end run",
                "--",
            ])
            .args([title, body])
            .status();
        if let Err(error) = sent {
            eprintln!("cryo: could not show a desktop notification: {error}");
        }
    })
    .detach();
}

#[cfg(target_os = "windows")]
pub(crate) fn notify(title: String, body: String, _: &App) {
    use windows::{
        UI::Notifications::{ToastNotification, ToastNotificationManager, ToastTemplateType},
        core::HSTRING,
    };
    let show = || -> windows::core::Result<()> {
        let xml = ToastNotificationManager::GetTemplateContent(ToastTemplateType::ToastText02)?;
        let lines = xml.GetElementsByTagName(&HSTRING::from("text"))?;
        for (index, text) in [title, body].into_iter().enumerate() {
            lines
                .Item(index as u32)?
                .AppendChild(&xml.CreateTextNode(&HSTRING::from(text))?)?;
        }
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from("dev.cryo.Cryo"))?
            .Show(&ToastNotification::CreateToastNotification(&xml)?)
    };
    if let Err(error) = show() {
        eprintln!("cryo: could not show a desktop notification: {error}");
    }
}
