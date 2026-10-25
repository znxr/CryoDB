use std::time::Duration;

use domain::NotificationLevel;
use ui::prelude::*;

use crate::{ResultsView, clipboard, format::thousands};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ExportFormat {
    Csv,
    Json,
    Excel,
    Parquet,
    SqlInsert,
    Markdown,
}

impl ExportFormat {
    pub const ALL: [ExportFormat; 6] = [
        Self::Csv,
        Self::Json,
        Self::Excel,
        Self::Parquet,
        Self::SqlInsert,
        Self::Markdown,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Json => "JSON",
            Self::Excel => "Excel",
            Self::Parquet => "Parquet",
            Self::SqlInsert => "SQL INSERT",
            Self::Markdown => "Markdown",
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Json => "json",
            Self::Excel => "xlsx",
            Self::Parquet => "parquet",
            Self::SqlInsert => "sql",
            Self::Markdown => "md",
        }
    }

    pub const fn icon(self) -> IconName {
        match self {
            Self::Csv => IconName::FileText,
            Self::Json => IconName::Braces,
            Self::Excel => IconName::Table,
            Self::Parquet => IconName::Columns,
            Self::SqlInsert => IconName::Database,
            Self::Markdown => IconName::FileCode,
        }
    }
}

impl ResultsView {
    pub(crate) fn start_export(&mut self, format: ExportFormat, cx: &mut Context<Self>) {
        let Some(result) = self.result.clone() else {
            return;
        };
        if self.exporting.is_some() {
            session::notify(
                cx,
                NotificationLevel::Info,
                "Export in progress",
                "Wait for the current export to finish.",
            );
            return;
        }
        let rows = result.row_count();
        let path = format!(
            "~/Downloads/{}.{}",
            clipboard::file_stem(result.statement()),
            format.extension()
        );
        self.exporting = Some(format!("Exporting {}…", format.label()).into());
        session::notify(
            cx,
            NotificationLevel::Info,
            format!("Exporting {}", format.label()),
            format!("Writing {} rows to {path}…", thousands(rows)),
        );
        cx.notify();
        self.export_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1400))
                .await;
            this.update(cx, |this, cx| {
                this.exporting = None;
                session::notify(
                    cx,
                    NotificationLevel::Success,
                    "Export finished",
                    format!("Exported {} rows to {path}", thousands(rows)),
                );
                cx.notify();
            })
            .ok();
        }));
    }
}
