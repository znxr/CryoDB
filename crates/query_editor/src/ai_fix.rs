use std::ops::Range;

use ai::{Provider, SchemaColumn, SchemaTable, SqlFix, SqlFixRequest};
use domain::{ObjectKind, QueryLanguage, SchemaObject};
use gpui::Task;
use settings::{AiStore, Settings};
use ui::prelude::*;

use crate::QueryItem;

const PREVIEW_LINES: usize = 10;

pub(crate) struct FailedRun {
    pub range: Range<usize>,
    pub sql: String,
    pub error: String,
}

pub(crate) enum FixStatus {
    Pending { _task: Task<()> },
    Ready(SqlFix),
    Failed(SharedString),
}

pub(crate) struct FixState {
    pub failed: FailedRun,
    pub status: FixStatus,
    pub stale: bool,
}

fn catalog_tables(objects: &[SchemaObject], schema: Option<&str>, out: &mut Vec<SchemaTable>) {
    for object in objects {
        match object.kind {
            ObjectKind::Database | ObjectKind::Schema => {
                catalog_tables(&object.children, Some(object.name.as_ref()), out)
            }
            ObjectKind::Group => catalog_tables(&object.children, schema, out),
            kind if kind.is_queryable() => out.push(SchemaTable {
                schema: schema.map(str::to_string),
                name: object.name.to_string(),
                kind: None,
                row_estimate: None,
                columns: object
                    .children
                    .iter()
                    .filter(|child| {
                        matches!(child.kind, ObjectKind::Column | ObjectKind::PrimaryKey)
                    })
                    .map(|child| SchemaColumn {
                        name: child.name.to_string(),
                        data_type: child.detail.as_deref().unwrap_or_default().to_string(),
                        nullable: true,
                        primary_key: child.kind == ObjectKind::PrimaryKey,
                    })
                    .collect(),
            }),
            _ => {}
        }
    }
}

impl QueryItem {
    pub(crate) fn ai_fix_available(&self, cx: &App) -> bool {
        if !Settings::get(cx).assistant.enabled {
            return false;
        }
        if !matches!(self.language(cx), QueryLanguage::Sql | QueryLanguage::Cql) {
            return false;
        }
        AiStore::global(cx).is_some_and(|store| {
            let store = store.read(cx);
            store.is_ready() && store.provider() != Provider::LocalCli
        })
    }

    pub(crate) fn start_fix(&mut self, cx: &mut Context<Self>) {
        let Some(failed) = self.last_failure.take() else {
            return;
        };
        let Some(store) = AiStore::global(cx) else {
            return;
        };
        let config = match store.read(cx).chat_config(0.0) {
            Ok(config) => config,
            Err(error) => {
                self.fix = Some(FixState {
                    failed,
                    status: FixStatus::Failed(error),
                    stale: false,
                });
                cx.notify();
                return;
            }
        };
        let session = self.session.read(cx);
        let Some(connection) = session.connection(self.document.doc.connection) else {
            return;
        };
        let mut tables = Vec::new();
        catalog_tables(&connection.objects, None, &mut tables);
        let known: Vec<String> = tables
            .iter()
            .map(|table| table.qualified_name())
            .chain(tables.iter().map(|table| table.name.clone()))
            .collect();
        let referenced = ai::referenced_tables(&failed.sql, &known, None);
        let mut schema: Vec<SchemaTable> = tables
            .iter()
            .filter(|table| {
                referenced.iter().any(|name| {
                    name.eq_ignore_ascii_case(&table.name)
                        || name.eq_ignore_ascii_case(&table.qualified_name())
                })
            })
            .cloned()
            .collect();
        if schema.is_empty() {
            schema = tables.into_iter().take(ai::SQL_FIX_MAX_TABLES).collect();
        }
        schema.truncate(ai::SQL_FIX_MAX_TABLES);
        let request = SqlFixRequest {
            driver: connection.driver.name().to_string(),
            query: failed.sql.clone(),
            error: failed.error.clone(),
            schema,
            referenced_tables: referenced,
            selected_table: None,
            database: connection.database.as_deref().map(str::to_string),
        };
        let task = cx.spawn(async move |this, cx| {
            let reply =
                runtime::spawn_result(async move { ai::generate_sql_fix(&config, &request).await })
                    .await;
            this.update(cx, |item, cx| {
                let Some(fix) = item.fix.as_mut() else {
                    return;
                };
                fix.status = match reply {
                    Ok(Ok(found)) => FixStatus::Ready(found),
                    Ok(Err(error)) => FixStatus::Failed(SharedString::from(error.to_string())),
                    Err(_) => FixStatus::Failed(SharedString::from(t("Cancelled"))),
                };
                cx.notify();
            })
            .ok();
        });
        self.fix = Some(FixState {
            failed,
            status: FixStatus::Pending { _task: task },
            stale: false,
        });
        cx.notify();
    }

    pub(crate) fn dismiss_fix(&mut self, cx: &mut Context<Self>) {
        if self.fix.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn apply_fix(&mut self, cx: &mut Context<Self>) {
        let Some(fix) = self.fix.as_mut() else {
            return;
        };
        let FixStatus::Ready(found) = &fix.status else {
            return;
        };
        let Some(mut fixed) = found.fixed_query.clone() else {
            return;
        };
        if !fix.failed.sql.trim_end().ends_with(';') {
            fixed = fixed
                .trim_end()
                .trim_end_matches(';')
                .trim_end()
                .to_string();
        }
        let range = fix.failed.range.clone();
        let text = self.document.doc.text.clone();
        if text.get(range.clone()) != Some(fix.failed.sql.as_str()) {
            fix.stale = true;
            cx.notify();
            return;
        }
        let mut next = String::with_capacity(text.len() + fixed.len());
        next.push_str(&text[..range.start]);
        next.push_str(&fixed);
        next.push_str(&text[range.end..]);
        self.fix = None;
        self.document.set_text(next);
        self.document.move_to_offset(range.start + fixed.len());
        self.edited(cx);
    }

    pub(crate) fn render_fix(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let fix = self.fix.as_ref()?;
        let colors = cx.theme().colors;
        let accent = colors.accent;
        let header = |label: SharedString| {
            h_flex()
                .w_full()
                .gap_2()
                .child(
                    Icon::new(IconName::Sparkles)
                        .size(IconSize::Small)
                        .color(Color::Accent),
                )
                .child(Label::new(label).size(LabelSize::Small))
                .child(div().flex_1())
        };
        let dismiss = Button::new("fix-dismiss", t("Dismiss"))
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Ghost)
            .on_click(cx.listener(|this, _, _, cx| this.dismiss_fix(cx)));
        let body = match &fix.status {
            FixStatus::Pending { .. } => v_flex().child(
                header(SharedString::from(t("Cryo AI is reading the error…")))
                    .child(
                        Spinner::new()
                            .id("fix-spinner")
                            .size(IconSize::XSmall)
                            .color(Color::Accent),
                    )
                    .child(dismiss),
            ),
            FixStatus::Failed(error) => v_flex()
                .gap_1()
                .child(
                    header(SharedString::from(t("Cryo AI could not suggest a fix"))).child(dismiss),
                )
                .child(
                    Label::new(error.clone())
                        .size(LabelSize::XSmall)
                        .color(Color::Danger),
                ),
            FixStatus::Ready(found) => {
                let confidence = (found.confidence * 100.0).round() as u32;
                let title = format!("{} · {confidence}%", t("Suggested fix"));
                let preview = found.fixed_query.as_ref().map(|query| {
                    let lines: Vec<&str> = query.lines().collect();
                    let more = lines.len().saturating_sub(PREVIEW_LINES);
                    v_flex()
                        .w_full()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(colors.border_variant)
                        .bg(colors.editor)
                        .children(lines.into_iter().take(PREVIEW_LINES).map(|line| {
                            div()
                                .text_size(rems_from_px(12.))
                                .font_mono(cx)
                                .text_color(colors.text)
                                .whitespace_nowrap()
                                .child(line.to_string())
                        }))
                        .when(more > 0, |this| {
                            this.child(
                                Label::new(format!("+{more} {}", t("more")))
                                    .size(LabelSize::XSmall)
                                    .color(Color::Muted),
                            )
                        })
                });
                let can_apply = found.fixed_query.is_some();
                v_flex()
                    .gap_1p5()
                    .child(
                        header(SharedString::from(title)).child(dismiss).child(
                            Button::new("fix-apply", t("Apply fix"))
                                .size(ButtonSize::Compact)
                                .style(ButtonStyle::Filled)
                                .icon(IconName::Check)
                                .disabled(!can_apply)
                                .on_click(cx.listener(|this, _, _, cx| this.apply_fix(cx))),
                        ),
                    )
                    .child(
                        Label::new(found.explanation.clone())
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .children(found.diff_summary.iter().map(|entry| {
                        Label::new(format!("• {entry}"))
                            .size(LabelSize::XSmall)
                            .color(Color::Muted)
                    }))
                    .children(preview)
                    .when(fix.stale, |this| {
                        this.child(
                            Label::new(t(
                                "The statement changed since it failed. Run it again to get a new suggestion.",
                            ))
                            .size(LabelSize::XSmall)
                            .color(Color::Warning),
                        )
                    })
            }
        };
        Some(
            div()
                .id("query-ai-fix")
                .w_full()
                .flex_none()
                .px_3()
                .py_2()
                .bg(accent.opacity(0.05))
                .border_b_1()
                .border_color(accent.opacity(0.35))
                .child(body)
                .into_any_element(),
        )
    }
}
