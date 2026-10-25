use std::{
    io,
    path::{Path, PathBuf},
};

use domain::NotificationLevel;
use gpui::AsyncApp;
use ui::prelude::*;

use crate::{ResultsView, clipboard, format::thousands};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ExportFormat {
    Csv,
    Json,
    SqlInsert,
    Markdown,
}

impl ExportFormat {
    pub const ALL: [ExportFormat; 4] = [Self::Csv, Self::Json, Self::SqlInsert, Self::Markdown];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Json => "JSON",
            Self::SqlInsert => "SQL INSERT",
            Self::Markdown => "Markdown",
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Json => "json",
            Self::SqlInsert => "sql",
            Self::Markdown => "md",
        }
    }

    pub const fn icon(self) -> IconName {
        match self {
            Self::Csv => IconName::FileText,
            Self::Json => IconName::Braces,
            Self::SqlInsert => IconName::Database,
            Self::Markdown => IconName::FileCode,
        }
    }
}

fn export_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let downloads = home.as_ref().map(|home| home.join("Downloads"));
    downloads
        .filter(|dir| dir.is_dir())
        .or(home)
        .unwrap_or_else(|| PathBuf::from("."))
}

async fn pick_path(name: &str, cx: &mut AsyncApp) -> Option<PathBuf> {
    let picked = cx
        .update(|cx| cx.prompt_for_new_path(&export_dir(), Some(name)))
        .ok()?;
    match picked.await {
        Ok(Ok(path)) => path,
        Ok(Err(error)) => {
            cx.update(|cx| {
                session::notify(
                    cx,
                    NotificationLevel::Error,
                    "Export failed",
                    error.to_string(),
                )
            })
            .ok();
            None
        }
        Err(_) => None,
    }
}

fn report(cx: &mut App, written: io::Result<PathBuf>, rows: Option<usize>) {
    match written {
        Ok(path) => {
            let target = display_path(&path);
            let body = match rows {
                Some(rows) => format!("{} rows written to {target}", thousands(rows)),
                None => format!("Written to {target}"),
            };
            session::notify(cx, NotificationLevel::Success, "Export finished", body);
        }
        Err(error) => session::notify(
            cx,
            NotificationLevel::Error,
            "Export failed",
            error.to_string(),
        ),
    }
}

fn display_path(path: &Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match home
        .as_deref()
        .and_then(|home| path.strip_prefix(home).ok())
    {
        Some(relative) => format!("~/{}", relative.display()),
        None => path.display().to_string(),
    }
}

pub fn save_text_as(name: String, text: String, cx: &mut App) {
    cx.spawn(async move |cx| {
        let Some(path) = pick_path(&name, cx).await else {
            return;
        };
        let written = cx
            .background_executor()
            .spawn(async move { std::fs::write(&path, text).map(|()| path) })
            .await;
        cx.update(|cx| report(cx, written, None)).ok();
    })
    .detach();
}

impl ResultsView {
    pub(crate) fn start_export(&mut self, format: ExportFormat, cx: &mut Context<Self>) {
        let (Some(result), Some(layout)) = (self.result.clone(), self.layout.as_ref()) else {
            return;
        };
        if self.exporting.is_some() {
            return;
        }
        let columns = layout.visible.to_vec();
        let rows = self.all_rows();
        let name = format!(
            "{}.{}",
            clipboard::file_stem(result.statement()),
            format.extension()
        );
        let label = SharedString::from(format!("Exporting {}…", format.label()));
        self.export_task = Some(cx.spawn(async move |this, cx| {
            let Some(path) = pick_path(&name, cx).await else {
                return;
            };
            this.update(cx, |this, cx| {
                this.exporting = Some(label);
                cx.notify();
            })
            .ok();
            let count = rows.len;
            let written = cx
                .background_executor()
                .spawn(async move {
                    let text = clipboard::export(result.as_ref(), &columns, &rows, format);
                    std::fs::write(&path, text).map(|()| path)
                })
                .await;
            this.update(cx, |this, cx| {
                this.exporting = None;
                report(cx, written, Some(count));
                cx.notify();
            })
            .ok();
        }));
    }
}
