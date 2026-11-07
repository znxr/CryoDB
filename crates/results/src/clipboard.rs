use domain::{ColumnType, DriverKind, ResultSet, Value};
use gpui::{App, ClipboardItem};

use crate::{
    columns::ColumnLayout, export::ExportFormat, format, rows::RowView, selection::Selection,
};

pub(crate) const COPY_CAP: usize = 50_000;

pub(crate) struct Copied {
    pub text: String,
    pub cells: usize,
    pub total: usize,
}

pub fn copy_to_clipboard(cx: &mut App, text: impl Into<String>) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
}

fn clean(text: &str) -> String {
    text.replace(['\t', '\n', '\r'], " ")
}

pub(crate) fn tsv(
    result: &dyn ResultSet,
    layout: &ColumnLayout,
    rows: &RowView,
    selection: &Selection,
) -> Copied {
    let cols: Vec<usize> = if selection.extra_rows.is_empty() {
        selection
            .cols()
            .filter_map(|col| layout.data_column(col))
            .collect()
    } else {
        layout.visible.to_vec()
    };
    let total = selection.cell_count(layout.visible.len());
    let mut text = String::new();
    let mut cells = 0;
    for (row, _) in selection.row_iter() {
        if row >= rows.len || cells >= COPY_CAP {
            break;
        }
        let data_row = rows.data_row(row);
        for (ix, col) in cols.iter().enumerate() {
            if ix > 0 {
                text.push('\t');
            }
            if let Some(value) = format::plain(result.value(data_row, *col)) {
                text.push_str(&clean(&value));
            }
            cells += 1;
        }
        text.push('\n');
    }
    if text.ends_with('\n') {
        text.pop();
    }
    Copied { text, cells, total }
}

fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn json_value(ty: ColumnType, value: Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(value) => value.to_string(),
        Value::Int(value) => value.to_string(),
        Value::Float(value) => value.to_string(),
        Value::Text(text) if ty == ColumnType::Json => text.into_owned(),
        Value::Text(text) => json_string(&text),
    }
}

fn csv_field(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_owned()
    }
}

fn sql_literal(value: Value, driver: Option<DriverKind>) -> String {
    if let Some(driver) = driver {
        return session::value_literal(driver, &value);
    }
    match value {
        Value::Null => "NULL".into(),
        Value::Bool(true) => "TRUE".into(),
        Value::Bool(false) => "FALSE".into(),
        Value::Int(value) => value.to_string(),
        Value::Float(value) => value.to_string(),
        Value::Text(text) => format!("'{}'", text.replace('\\', "\\\\").replace('\'', "''")),
    }
}

fn sql_ident(name: &str, driver: Option<DriverKind>) -> String {
    match driver {
        Some(driver) => session::sql_text::quote_ident(driver, name),
        None => quote_ident(name),
    }
}

fn quote_ident(name: &str) -> String {
    let simple = name
        .chars()
        .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_');
    if simple {
        name.to_owned()
    } else {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
}

fn markdown_cell(text: &str) -> String {
    clean(text).replace('|', "\\|")
}

pub(crate) fn row_json(result: &dyn ResultSet, cols: &[usize], data_row: usize) -> String {
    let columns = result.columns();
    let fields: Vec<String> = cols
        .iter()
        .filter_map(|col| {
            let column = columns.get(*col)?;
            Some(format!(
                "  {}: {}",
                json_string(&column.name),
                json_value(column.ty, result.value(data_row, *col))
            ))
        })
        .collect();
    format!("{{\n{}\n}}", fields.join(",\n"))
}

fn csv_header(result: &dyn ResultSet, cols: &[usize]) -> String {
    let columns = result.columns();
    cols.iter()
        .filter_map(|col| columns.get(*col).map(|column| csv_field(&column.name)))
        .collect::<Vec<_>>()
        .join(",")
}

fn csv_values(result: &dyn ResultSet, cols: &[usize], data_row: usize) -> String {
    cols.iter()
        .map(|col| csv_field(&format::plain(result.value(data_row, *col)).unwrap_or_default()))
        .collect::<Vec<_>>()
        .join(",")
}

pub(crate) fn row_csv(result: &dyn ResultSet, cols: &[usize], data_row: usize) -> String {
    format!(
        "{}\n{}",
        csv_header(result, cols),
        csv_values(result, cols, data_row)
    )
}

pub(crate) fn row_insert(
    result: &dyn ResultSet,
    cols: &[usize],
    data_row: usize,
    driver: Option<DriverKind>,
) -> String {
    let columns = result.columns();
    let names: Vec<String> = cols
        .iter()
        .filter_map(|col| {
            columns
                .get(*col)
                .map(|column| sql_ident(&column.name, driver))
        })
        .collect();
    let values: Vec<String> = cols
        .iter()
        .map(|col| sql_literal(result.value(data_row, *col), driver))
        .collect();
    format!(
        "INSERT INTO {} ({}) VALUES ({});",
        table_name(result.statement()),
        names.join(", "),
        values.join(", ")
    )
}

fn markdown(result: &dyn ResultSet, cols: &[usize], rows: &RowView) -> String {
    let columns = result.columns();
    let header: Vec<String> = cols
        .iter()
        .filter_map(|col| columns.get(*col).map(|column| markdown_cell(&column.name)))
        .collect();
    let mut lines = vec![
        format!("| {} |", header.join(" | ")),
        format!("|{}|", vec![" --- "; header.len()].join("|")),
    ];
    lines.extend((0..rows.len).map(|row| {
        let data_row = rows.data_row(row);
        let cells: Vec<String> = cols
            .iter()
            .map(|col| {
                format::plain(result.value(data_row, *col))
                    .map_or_else(|| "NULL".to_owned(), |text| markdown_cell(&text))
            })
            .collect();
        format!("| {} |", cells.join(" | "))
    }));
    lines.join("\n")
}

pub(crate) fn export_text(
    result: &dyn ResultSet,
    cols: &[usize],
    rows: &RowView,
    format: ExportFormat,
    driver: Option<DriverKind>,
) -> Option<String> {
    let data_rows = (0..rows.len).map(|row| rows.data_row(row));
    Some(match format {
        ExportFormat::Csv => std::iter::once(csv_header(result, cols))
            .chain(data_rows.map(|row| csv_values(result, cols, row)))
            .collect::<Vec<_>>()
            .join("\n"),
        ExportFormat::Tsv => {
            let header = cols
                .iter()
                .filter_map(|col| result.columns().get(*col))
                .map(|column| clean(&column.name))
                .collect::<Vec<_>>()
                .join("\t");
            std::iter::once(header)
                .chain(data_rows.map(|row| {
                    cols.iter()
                        .map(|col| {
                            format::plain(result.value(row, *col))
                                .map(|value| clean(&value))
                                .unwrap_or_default()
                        })
                        .collect::<Vec<_>>()
                        .join("\t")
                }))
                .collect::<Vec<_>>()
                .join("\n")
        }
        ExportFormat::Json => {
            let objects: Vec<String> = data_rows.map(|row| row_json(result, cols, row)).collect();
            format!("[\n{}\n]", objects.join(",\n"))
        }
        ExportFormat::SqlInsert => data_rows
            .map(|row| row_insert(result, cols, row, driver))
            .collect::<Vec<_>>()
            .join("\n"),
        ExportFormat::Markdown => markdown(result, cols, rows),
        ExportFormat::Xlsx => return None,
    })
}

pub(crate) fn table_name(statement: &str) -> String {
    let mut words = statement.split_whitespace();
    words
        .by_ref()
        .find(|word| word.eq_ignore_ascii_case("from"))
        .and_then(|_| words.next())
        .map(|token| {
            token
                .trim_matches(|ch: char| matches!(ch, ',' | ';' | ')' | '('))
                .replace(['`', '"', '[', ']'], "")
        })
        .filter(|token| {
            !token.is_empty()
                && token
                    .chars()
                    .all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '.')
        })
        .unwrap_or_else(|| "results".into())
}

pub(crate) fn file_stem(statement: &str) -> String {
    let table = table_name(statement);
    table.rsplit('.').next().unwrap_or("results").to_owned()
}

#[cfg(test)]
mod injection_tests {
    use super::*;

    fn text(value: &str) -> Value {
        Value::Text(value.to_string().into())
    }

    #[test]
    fn insert_literals_escape_backslashes_where_the_engine_needs_it() {
        let payload = "\\'); DROP TABLE users; -- ";
        assert_eq!(
            sql_literal(text(payload), Some(DriverKind::MySql)),
            "'\\\\''); DROP TABLE users; -- '"
        );
        assert_eq!(
            sql_literal(text(payload), Some(DriverKind::ClickHouse)),
            "'\\\\''); DROP TABLE users; -- '"
        );
        assert_eq!(
            sql_literal(text(payload), Some(DriverKind::Postgres)),
            "'\\''); DROP TABLE users; -- '"
        );
        assert_eq!(
            sql_literal(text(payload), None),
            "'\\\\''); DROP TABLE users; -- '"
        );
    }

    #[test]
    fn insert_identifiers_follow_the_dialect() {
        assert_eq!(sql_ident("name", Some(DriverKind::MySql)), "`name`");
        assert_eq!(sql_ident("na\"me", None), "\"na\"\"me\"");
    }
}
