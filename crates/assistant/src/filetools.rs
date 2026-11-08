use std::{path::Path, sync::Arc};

use ai::{ChartKind as ArgKind, ExportResultsArgs, ImportFileArgs, ShowChartArgs, ToolResult};
use domain::{
    Chart, ChartKind, ChartSeries, NotificationLevel, QueryLanguage, ResultSet, ToolOutput, Value,
};
use gpui::{AsyncApp, PathPromptOptions, SharedString};
use session::{
    db::StatementOutcome,
    import::{
        create_import_sql, import_batch_rows, import_statements, infer_columns, match_columns,
        read_import,
    },
    sql_text::select_rows,
};
use ui::t;

use crate::dbtools::{
    ToolEnv, ToolRun, closed, connected, execute, shared_error, split_table, value_text,
};

const EXPORT_ROWS: usize = 100_000;
const CHART_ROWS: usize = 500;
const BAR_ROWS: usize = 40;
const PIE_SLICES: usize = 10;
const LABEL_CHARS: usize = 40;
const SHARED_POINTS: usize = 60;
const PREVIEW_ROWS: usize = 50;
const FILE_NAME_CHARS: usize = 120;

fn suggested_name(name: Option<&str>, extension: &str) -> String {
    let base = name
        .and_then(|name| Path::new(name.trim()).file_name())
        .and_then(|name| name.to_str())
        .map(|name| {
            name.chars()
                .filter(|ch| !ch.is_control() && !matches!(ch, '/' | '\\' | ':'))
                .take(FILE_NAME_CHARS)
                .collect::<String>()
        })
        .map(|name| name.trim().trim_start_matches('.').to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| String::from("cryo-export"));
    let suffix = format!(".{extension}");
    if base.to_ascii_lowercase().ends_with(&suffix) {
        base
    } else {
        format!("{base}{suffix}")
    }
}

fn notify(cx: &mut AsyncApp, level: NotificationLevel, title: &str, body: String) {
    let title = title.to_string();
    cx.update(|cx| session::notify(cx, level, title, body)).ok();
}

fn first_rows(
    outcomes: &[StatementOutcome],
    share_rows: bool,
) -> Result<Arc<session::db::QueryResult>, String> {
    if let Some(error) = outcomes.iter().find_map(StatementOutcome::error) {
        return Err(shared_error(error, share_rows));
    }
    outcomes
        .iter()
        .rev()
        .find_map(StatementOutcome::rows)
        .cloned()
        .ok_or_else(|| String::from("The query did not return rows."))
}

pub(crate) async fn export_results(
    args: ExportResultsArgs,
    env: &ToolEnv,
    cx: &mut AsyncApp,
) -> Result<ToolRun, String> {
    let target = connected(args.connection.as_deref(), env, cx).await?;
    let outcomes = execute(&target, args.sql.clone(), true, EXPORT_ROWS, false, env, cx).await?;
    let result = first_rows(&outcomes, env.share_rows)?;
    let extension = args.format.extension();
    let name = suggested_name(args.file_name.as_deref(), extension);
    let Some(path) = results::pick_export_path(&name, cx).await else {
        return Ok(ToolRun::text(
            "The user closed the save dialog, so nothing was saved. Don't retry unless they ask.",
        ));
    };
    let count = result.row_count();
    let truncated = result.is_truncated();
    let driver = target.driver;
    let destination = path.clone();
    cx.background_executor()
        .spawn(async move {
            results::write_result_file(result.as_ref(), extension, Some(driver), &destination)
        })
        .await
        .map_err(|error| format!("Could not save the file: {error}"))?;
    let shown = results::export_display_path(&path);
    notify(
        cx,
        NotificationLevel::Success,
        t("Export finished"),
        ui::tf("{} rows written to {}", &[&count, &shown]),
    );
    let file = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut text = format!("Saved {count} rows to the file {file} that the user picked.");
    if truncated {
        text.push_str(&format!(
            " Only the first {EXPORT_ROWS} rows were saved; tell the user."
        ));
    }
    Ok(ToolRun::text(text))
}

async fn pick_file(cx: &mut AsyncApp) -> Result<Option<std::path::PathBuf>, String> {
    let picked = cx
        .update(|cx| {
            cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some(SharedString::from(t("Import"))),
            })
        })
        .map_err(|_| closed())?;
    Ok(match picked.await {
        Ok(Ok(Some(paths))) => paths.into_iter().next(),
        _ => None,
    })
}

pub(crate) async fn import_file(
    args: ImportFileArgs,
    env: &ToolEnv,
    cx: &mut AsyncApp,
) -> Result<ToolRun, String> {
    let target = connected(args.connection.as_deref(), env, cx).await?;
    if target.read_only {
        return Err(String::from(t(
            "This connection is read-only, so nothing was imported.",
        )));
    }
    if target.driver.info().language != QueryLanguage::Sql {
        return Err(String::from(t("Importing files works with SQL databases.")));
    }
    let (schema, table) = split_table(args.schema.as_deref(), &args.table);
    if table.is_empty() || table.chars().any(char::is_control) {
        return Err(String::from("import_file needs a plain table name."));
    }
    let schema = schema.unwrap_or_default();
    let label = if schema.is_empty() {
        table.clone()
    } else {
        format!("{schema}.{table}")
    };
    let Some(path) = pick_file(cx).await? else {
        return Ok(ToolRun::text(
            "The user closed the file picker, so nothing was imported. Don't retry unless they ask.",
        ));
    };
    let file = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let data = cx
        .background_executor()
        .spawn(async move { read_import(&path) })
        .await?;
    if data.rows.is_empty() {
        return Err(format!("{file} has column names but no rows."));
    }
    let probe = select_rows(target.driver, &schema, &table, 0);
    let existing = execute(&target, probe, true, 1, false, env, cx)
        .await
        .ok()
        .and_then(|outcomes| first_rows(&outcomes, true).ok())
        .map(|rows| {
            rows.columns()
                .iter()
                .map(|column| column.name.clone())
                .collect::<Vec<_>>()
        });
    let mut created = None;
    let (targets, ignored) = match existing {
        Some(columns) => {
            let (matched, ignored) = match_columns(&data.columns, &columns);
            if matched.is_empty() {
                return Err(format!(
                    "None of the file's columns ({}) exist in {label}, whose columns are {}.",
                    data.columns.join(", "),
                    columns.join(", ")
                ));
            }
            (matched, ignored)
        }
        None if !args.create => {
            return Err(format!(
                "{label} does not exist. Ask the user whether to create it, then call import_file with create = true."
            ));
        }
        None => {
            let inferred = infer_columns(&data, target.driver);
            let sql = create_import_sql(target.driver, &schema, &table, &inferred);
            let outcomes = execute(&target, sql.clone(), false, 1, true, env, cx).await?;
            if let Some(error) = outcomes.iter().find_map(StatementOutcome::error) {
                return Err(format!(
                    "Could not create {label}: {}\nStatement: {sql}",
                    shared_error(error, env.share_rows)
                ));
            }
            created = Some((sql, inferred.clone()));
            let targets = inferred
                .into_iter()
                .enumerate()
                .map(|(index, column)| (index, column.name, Some(column.ty)))
                .collect();
            (targets, Vec::new())
        }
    };
    let total = data.rows.len();
    let per_statement = import_batch_rows(target.driver);
    let statements = import_statements(target.driver, &schema, &table, &data, &targets);
    let mut inserted = 0;
    for statement in statements {
        if env.cancel.is_cancelled() {
            return Err(format!(
                "Stopped by the user after {inserted} of {total} rows were added to {label}."
            ));
        }
        let outcomes = execute(&target, statement, false, 1, false, env, cx)
            .await
            .map_err(|error| {
                format!("Stopped after {inserted} of {total} rows were added to {label}: {error}")
            })?;
        if let Some(error) = outcomes.iter().find_map(StatementOutcome::error) {
            return Err(format!(
                "Stopped after {inserted} of {total} rows were added to {label}: {}",
                shared_error(error, env.share_rows)
            ));
        }
        inserted = (inserted + per_statement).min(total);
    }
    let session = crate::dbtools::session(cx)?;
    let id = target.id;
    session
        .update(cx, |session, cx| session.refresh_catalog(id, cx).detach())
        .ok();
    notify(
        cx,
        NotificationLevel::Success,
        t("Import finished"),
        ui::tf("{} rows imported into {}", &[&inserted, &label]),
    );
    let mut text = format!("Imported {inserted} rows from {file} into {label}.");
    if let Some((_, columns)) = &created {
        let described = columns
            .iter()
            .map(|column| {
                let ty = format!("{:?}", column.ty).to_lowercase();
                format!("{} {ty}", column.name)
            })
            .collect::<Vec<_>>()
            .join(", ");
        text.push_str(&format!(" Created the table with columns: {described}."));
    } else {
        text.push_str(&format!(
            " Columns filled: {}.",
            targets
                .iter()
                .map(|(_, name, _)| name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !ignored.is_empty() {
        text.push_str(&format!(
            " Skipped file columns that the table doesn't have: {}.",
            ignored.join(", ")
        ));
    }
    if data.truncated {
        text.push_str(" The file was larger than Cryo's import limit, so only part of it was loaded; tell the user.");
    }
    let preview = ToolOutput::Table {
        columns: data
            .columns
            .iter()
            .map(|name| Arc::from(name.as_str()))
            .collect(),
        rows: data
            .rows
            .iter()
            .take(PREVIEW_ROWS)
            .map(|row| {
                row.iter()
                    .map(|cell| Arc::from(cell.as_deref().unwrap_or("NULL")))
                    .collect()
            })
            .collect(),
    };
    Ok(ToolRun {
        result: ToolResult::text(text),
        output: Some(match created {
            Some((sql, _)) if inserted == 0 => ToolOutput::Sql(Arc::from(sql)),
            _ => preview,
        }),
    })
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Null => Some(0.),
        Value::Int(value) => Some(*value as f64),
        Value::Float(value) => Some(*value),
        Value::Bool(flag) => Some(f64::from(u8::from(*flag))),
        Value::Text(text) => text.trim().parse::<f64>().ok(),
    }
    .filter(|value| value.is_finite())
}

fn short(text: &str) -> Arc<str> {
    match text.char_indices().nth(LABEL_CHARS) {
        Some((index, _)) => Arc::from(format!("{}…", &text[..index])),
        None => Arc::from(text),
    }
}

pub(crate) fn build_chart(
    result: &dyn ResultSet,
    args: &ShowChartArgs,
) -> Result<(Chart, bool), String> {
    let names = result
        .columns()
        .iter()
        .map(|column| column.name.to_string())
        .collect::<Vec<_>>();
    let find = |wanted: &str| {
        names
            .iter()
            .position(|name| name.eq_ignore_ascii_case(wanted.trim()))
            .ok_or_else(|| {
                format!(
                    "The query has no column `{}`. Its columns are {}.",
                    wanted.trim(),
                    names.join(", ")
                )
            })
    };
    let x = find(&args.x)?;
    let mut ys = args
        .y
        .iter()
        .filter(|name| !name.trim().is_empty())
        .take(4)
        .map(|name| find(name))
        .collect::<Result<Vec<_>, _>>()?;
    let kind = match args.kind {
        ArgKind::Bar => ChartKind::Bar,
        ArgKind::Line => ChartKind::Line,
        ArgKind::Pie => ChartKind::Pie,
    };
    if kind == ChartKind::Pie {
        ys.truncate(1);
    }
    let limit = match kind {
        ChartKind::Bar => BAR_ROWS,
        ChartKind::Line => CHART_ROWS,
        ChartKind::Pie => usize::MAX,
    };
    let rows = result.row_count();
    let cut = rows > limit;
    let rows = rows.min(limit);
    let mut labels = (0..rows)
        .map(|row| {
            short(&value_text(&result.value(row, x)).unwrap_or_else(|| String::from("NULL")))
        })
        .collect::<Vec<_>>();
    let mut series = Vec::new();
    for column in ys {
        let values = (0..rows)
            .map(|row| {
                number(&result.value(row, column)).ok_or_else(|| {
                    format!(
                        "Column `{}` has values that are not numbers; pick a numeric column for y.",
                        names[column]
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        series.push(ChartSeries {
            name: Arc::from(names[column].as_str()),
            values,
        });
    }
    if kind == ChartKind::Pie
        && let Some(first) = series.first_mut()
    {
        for value in &mut first.values {
            *value = value.max(0.);
        }
        if first.values.len() > PIE_SLICES {
            let rest: f64 = first.values[PIE_SLICES - 1..].iter().sum();
            first.values.truncate(PIE_SLICES - 1);
            first.values.push(rest);
            labels.truncate(PIE_SLICES - 1);
            labels.push(Arc::from(t("Other")));
        }
    }
    let title = args
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map(|title| title.chars().take(80).collect::<String>())
        .unwrap_or_else(|| {
            let ys = series
                .iter()
                .map(|series| series.name.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            format!("{ys} · {}", names[x])
        });
    Ok((
        Chart {
            kind,
            title: Arc::from(title),
            labels,
            series,
        },
        cut,
    ))
}

pub(crate) async fn show_chart(
    args: ShowChartArgs,
    env: &ToolEnv,
    cx: &mut AsyncApp,
) -> Result<ToolRun, String> {
    let target = connected(args.connection.as_deref(), env, cx).await?;
    let outcomes = execute(&target, args.sql.clone(), true, CHART_ROWS, false, env, cx).await?;
    let result = first_rows(&outcomes, env.share_rows)?;
    if result.row_count() == 0 {
        return Err(String::from(
            "The query returned no rows, so there is nothing to draw.",
        ));
    }
    let (chart, cut) = build_chart(result.as_ref(), &args)?;
    let points = chart.labels.len();
    let mut text = format!(
        "The chart \"{}\" is shown to the user with {points} points.",
        chart.title
    );
    if cut || result.is_truncated() {
        text.push_str(
            " Only the first rows were drawn; aggregate or filter the query to show everything.",
        );
    }
    let result = if env.share_rows {
        let mut columns = vec![String::from("label")];
        columns.extend(chart.series.iter().map(|series| series.name.to_string()));
        let rows = (0..points.min(SHARED_POINTS))
            .map(|row| {
                let mut cells = vec![Some(chart.labels[row].to_string())];
                cells.extend(
                    chart
                        .series
                        .iter()
                        .map(|series| Some(series.values[row].to_string())),
                );
                cells
            })
            .collect();
        let mut result = ToolResult::table(columns, rows, None);
        if let ai::ToolContent::Table { total_rows, .. } = &mut result.content
            && points > SHARED_POINTS
        {
            *total_rows = Some(points as u64);
        }
        ToolResult::text(format!("{text}\n{}", result.render_for_model(8_000)))
    } else {
        ToolResult::text(format!(
            "{text} Its values are hidden by the user's Share result rows setting; describe the chart without guessing numbers."
        ))
    };
    Ok(ToolRun {
        result,
        output: Some(ToolOutput::Chart(Arc::new(chart))),
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use domain::{Column, ColumnType};

    use super::*;

    struct Rows(Vec<Column>, Vec<Vec<Value>>);

    impl ResultSet for Rows {
        fn columns(&self) -> &[Column] {
            &self.0
        }
        fn row_count(&self) -> usize {
            self.1.len()
        }
        fn value(&self, row: usize, column: usize) -> Value {
            self.1[row][column].clone()
        }
        fn elapsed(&self) -> Duration {
            Duration::ZERO
        }
        fn statement(&self) -> &str {
            ""
        }
    }

    fn rows(count: i64) -> Rows {
        Rows(
            vec![
                Column::new("country", ColumnType::Text),
                Column::new("total", ColumnType::Integer),
                Column::new("note", ColumnType::Text),
            ],
            (0..count)
                .map(|ix| {
                    vec![
                        Value::Text(format!("c{ix}").into()),
                        Value::Int(ix + 1),
                        Value::Text("n/a".into()),
                    ]
                })
                .collect(),
        )
    }

    fn args(kind: ArgKind, y: &[&str]) -> ShowChartArgs {
        ShowChartArgs {
            connection: None,
            sql: String::from("SELECT 1"),
            kind,
            x: String::from("Country"),
            y: y.iter().map(|y| y.to_string()).collect(),
            title: None,
        }
    }

    #[test]
    fn charts_pick_columns_by_name_and_reject_text_values() {
        let (chart, cut) = build_chart(&rows(3), &args(ArgKind::Bar, &["total"])).unwrap();
        assert!(!cut);
        assert_eq!(chart.labels.len(), 3);
        assert_eq!(chart.series[0].values, vec![1., 2., 3.]);
        assert_eq!(&*chart.title, "total · country");
        assert!(build_chart(&rows(3), &args(ArgKind::Bar, &["note"])).is_err());
        assert!(build_chart(&rows(3), &args(ArgKind::Bar, &["missing"])).is_err());
    }

    #[test]
    fn pies_fold_small_slices_into_other() {
        let (chart, _) = build_chart(&rows(15), &args(ArgKind::Pie, &["total", "total"])).unwrap();
        assert_eq!(chart.series.len(), 1);
        assert_eq!(chart.labels.len(), PIE_SLICES);
        assert_eq!(&*chart.labels[PIE_SLICES - 1], "Other");
        assert_eq!(chart.series[0].values.iter().sum::<f64>(), 120.);
        let (bars, cut) = build_chart(&rows(60), &args(ArgKind::Bar, &["total"])).unwrap();
        assert!(cut);
        assert_eq!(bars.labels.len(), BAR_ROWS);
    }

    #[test]
    fn suggested_file_names_stay_in_the_folder() {
        assert_eq!(
            suggested_name(Some("../../etc/passwd"), "csv"),
            "passwd.csv"
        );
        assert_eq!(suggested_name(Some("sales.xlsx"), "xlsx"), "sales.xlsx");
        assert_eq!(suggested_name(None, "json"), "cryo-export.json");
        assert_eq!(suggested_name(Some(".hidden"), "md"), "hidden.md");
    }
}
