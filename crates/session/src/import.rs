use std::{collections::HashSet, io::Cursor, path::Path, sync::Arc, time::Duration};

use calamine::{Data, Reader};
use domain::{Column, ColumnType, DriverKind, ResultSet, Value};
use serde_json::Value as Json;

use crate::transfer::{TransferColumn, create_table_sql, insert_statements};

pub const MAX_IMPORT_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_IMPORT_ROWS: usize = 200_000;
pub const MAX_IMPORT_COLUMNS: usize = 500;
const NAME_CHARS: usize = 63;
const INSERT_BATCH: usize = 500;

#[derive(Clone, PartialEq, Debug, Default)]
pub struct ImportTable {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    pub truncated: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Format {
    Delimited(Option<char>),
    Json,
    Sheet,
}

fn format_for(path: &Path) -> Format {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "tsv" | "tab" => Format::Delimited(Some('\t')),
        "json" | "ndjson" | "jsonl" => Format::Json,
        "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" => Format::Sheet,
        _ => Format::Delimited(None),
    }
}

pub fn read_import(path: &Path) -> Result<ImportTable, String> {
    let size = std::fs::metadata(path)
        .map_err(|error| format!("Could not read the file: {error}"))?
        .len();
    if size > MAX_IMPORT_BYTES {
        return Err(format!(
            "The file is {} MB; Cryo imports files up to {} MB.",
            size / (1024 * 1024),
            MAX_IMPORT_BYTES / (1024 * 1024)
        ));
    }
    let bytes = std::fs::read(path).map_err(|error| format!("Could not read the file: {error}"))?;
    let table = match format_for(path) {
        Format::Sheet => parse_sheet(bytes)?,
        format => {
            let text = String::from_utf8(bytes).map_err(|_| {
                String::from("The file is not UTF-8 text. Save it as UTF-8 CSV and try again.")
            })?;
            let text = text.trim_start_matches('\u{feff}');
            match format {
                Format::Json => parse_json(text)?,
                Format::Delimited(delimiter) => parse_delimited(text, delimiter),
                Format::Sheet => unreachable!(),
            }
        }
    };
    if table.columns.is_empty() {
        return Err(String::from("The file has no columns."));
    }
    Ok(table)
}

fn sniff(text: &str) -> char {
    let first = text.lines().next().unwrap_or_default();
    [',', ';', '\t', '|']
        .into_iter()
        .max_by_key(|delimiter| first.matches(*delimiter).count())
        .filter(|delimiter| first.contains(*delimiter))
        .unwrap_or(',')
}

pub fn parse_delimited(text: &str, delimiter: Option<char>) -> ImportTable {
    let delimiter = delimiter.unwrap_or_else(|| sniff(text));
    let mut records = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut started = false;
    let mut chars = text.chars().peekable();
    let mut truncated = false;
    while let Some(ch) = chars.next() {
        if quoted {
            match ch {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => quoted = false,
                ch => field.push(ch),
            }
            continue;
        }
        match ch {
            '"' if field.is_empty() => {
                quoted = true;
                started = true;
            }
            ch if ch == delimiter => {
                record.push(std::mem::take(&mut field));
                started = true;
            }
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' | '\r' => {
                if started || !field.is_empty() || !record.is_empty() {
                    record.push(std::mem::take(&mut field));
                    records.push(std::mem::take(&mut record));
                }
                started = false;
                if records.len() > MAX_IMPORT_ROWS {
                    truncated = true;
                    break;
                }
            }
            ch => {
                field.push(ch);
                started = true;
            }
        }
    }
    if !truncated && (started || !field.is_empty() || !record.is_empty()) {
        record.push(field);
        records.push(record);
    }
    let mut records = records.into_iter();
    let header = records.next().unwrap_or_default();
    let mut table = table_from(
        header,
        records.map(|row| row.into_iter().map(Some).collect()),
    );
    table.truncated |= truncated;
    table
}

pub fn parse_json(text: &str) -> Result<ImportTable, String> {
    let trimmed = text.trim();
    let items: Vec<Json> = if trimmed.starts_with('[') {
        match serde_json::from_str(trimmed) {
            Ok(Json::Array(items)) => items,
            _ => return Err(String::from("The JSON file is not a list of objects.")),
        }
    } else {
        serde_json::Deserializer::from_str(trimmed)
            .into_iter::<Json>()
            .take(MAX_IMPORT_ROWS + 1)
            .collect::<Result<_, _>>()
            .map_err(|error| format!("The JSON file is not valid: {error}"))?
    };
    let mut names: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for item in &items {
        let Json::Object(object) = item else {
            return Err(String::from("Every JSON item must be an object."));
        };
        for key in object.keys() {
            if seen.insert(key.clone()) {
                names.push(key.clone());
            }
        }
    }
    let rows = items.iter().map(|item| {
        names
            .iter()
            .map(|name| match item.get(name) {
                None | Some(Json::Null) => None,
                Some(Json::String(text)) => Some(text.clone()),
                Some(other) => Some(other.to_string()),
            })
            .collect()
    });
    let rows: Vec<Vec<Option<String>>> = rows.collect();
    Ok(table_from(names, rows.into_iter()))
}

fn sheet_cell(cell: &Data) -> Option<String> {
    match cell {
        Data::Empty | Data::Error(_) => None,
        Data::String(text) | Data::DateTimeIso(text) | Data::DurationIso(text) => {
            Some(text.clone())
        }
        Data::Int(value) => Some(value.to_string()),
        Data::Float(value) if value.fract() == 0. && value.abs() < 9.0e15 => {
            Some(format!("{}", *value as i64))
        }
        Data::Float(value) => Some(value.to_string()),
        Data::Bool(flag) => Some(flag.to_string()),
        Data::DateTime(stamp) => match stamp.as_datetime() {
            Some(moment) if moment.time() == chrono::NaiveTime::MIN => {
                Some(moment.format("%Y-%m-%d").to_string())
            }
            Some(moment) => Some(moment.format("%Y-%m-%d %H:%M:%S").to_string()),
            None => Some(stamp.as_f64().to_string()),
        },
    }
}

pub fn parse_sheet(bytes: Vec<u8>) -> Result<ImportTable, String> {
    let mut workbook = calamine::open_workbook_auto_from_rs(Cursor::new(bytes))
        .map_err(|error| format!("Could not open the spreadsheet: {error}"))?;
    let range = workbook
        .worksheet_range_at(0)
        .ok_or_else(|| String::from("The spreadsheet has no sheets."))?
        .map_err(|error| format!("Could not read the first sheet: {error}"))?;
    let mut rows = range
        .rows()
        .map(|row| row.iter().map(sheet_cell).collect::<Vec<_>>())
        .skip_while(|row| row.iter().all(Option::is_none));
    let header = rows
        .next()
        .unwrap_or_default()
        .into_iter()
        .map(Option::unwrap_or_default)
        .collect();
    Ok(table_from(header, rows))
}

fn clean_cell(cell: Option<String>) -> Option<String> {
    let cell = cell?;
    let cell = if cell.contains('\0') {
        cell.replace('\0', "")
    } else {
        cell
    };
    (!cell.trim().is_empty()).then_some(cell)
}

fn column_name(raw: &str, index: usize) -> String {
    let name: String = raw
        .trim()
        .chars()
        .filter(|ch| !ch.is_control())
        .take(NAME_CHARS)
        .collect();
    let name = name.trim().to_string();
    if name.is_empty() {
        format!("column_{}", index + 1)
    } else {
        name
    }
}

fn table_from(header: Vec<String>, rows: impl Iterator<Item = Vec<Option<String>>>) -> ImportTable {
    let mut taken = HashSet::new();
    let mut columns = Vec::new();
    for (index, raw) in header.iter().take(MAX_IMPORT_COLUMNS).enumerate() {
        let base = column_name(raw, index);
        let mut name = base.clone();
        let mut suffix = 2;
        while !taken.insert(name.to_lowercase()) {
            name = format!("{base}_{suffix}");
            suffix += 1;
        }
        columns.push(name);
    }
    let width = columns.len();
    let mut out = Vec::new();
    let mut truncated = header.len() > MAX_IMPORT_COLUMNS;
    for row in rows {
        if out.len() == MAX_IMPORT_ROWS {
            truncated = true;
            break;
        }
        let mut row: Vec<Option<String>> = row.into_iter().take(width).map(clean_cell).collect();
        if row.iter().all(Option::is_none) {
            continue;
        }
        row.resize(width, None);
        out.push(row);
    }
    ImportTable {
        columns,
        rows: out,
        truncated,
    }
}

fn is_int(text: &str) -> bool {
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    !digits.is_empty()
        && digits.chars().all(|ch| ch.is_ascii_digit())
        && (digits.len() == 1 || !digits.starts_with('0'))
}

fn is_number(text: &str) -> bool {
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    let mut parts = digits.splitn(2, '.');
    let whole = parts.next().unwrap_or_default();
    let fraction = parts.next();
    let digits_only = |part: &str| part.chars().all(|ch| ch.is_ascii_digit());
    if whole.len() > 1 && whole.starts_with('0') {
        return false;
    }
    match fraction {
        Some(fraction) => {
            !(whole.is_empty() && fraction.is_empty())
                && digits_only(whole)
                && digits_only(fraction)
                && !fraction.is_empty()
        }
        None => !whole.is_empty() && digits_only(whole),
    }
}

fn is_bool(text: &str) -> bool {
    matches!(text.to_ascii_lowercase().as_str(), "true" | "false")
}

fn is_date(text: &str) -> bool {
    chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").is_ok()
}

fn is_datetime(text: &str) -> bool {
    let text = text.trim_end_matches('Z');
    [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M",
    ]
    .iter()
    .any(|format| chrono::NaiveDateTime::parse_from_str(text, format).is_ok())
        || chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S%.f").is_ok()
        || chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f").is_ok()
}

fn infer(values: impl Iterator<Item = String>, dates: bool) -> (ColumnType, &'static str) {
    let mut int = true;
    let mut big = false;
    let mut number = true;
    let mut boolean = true;
    let mut date = dates;
    let mut datetime = dates;
    let mut any = false;
    for value in values {
        let value = value.trim();
        any = true;
        if int && is_int(value) {
            big |= value.parse::<i32>().is_err();
            if value.parse::<i64>().is_err() {
                int = false;
            }
        } else {
            int = false;
        }
        number &= is_number(value);
        boolean &= is_bool(value);
        date &= is_date(value);
        datetime &= is_date(value) || is_datetime(value);
        if !(int || number || boolean || date || datetime) {
            break;
        }
    }
    if !any {
        return (ColumnType::Text, "");
    }
    match () {
        _ if boolean => (ColumnType::Boolean, ""),
        _ if int && big => (ColumnType::BigInt, ""),
        _ if int => (ColumnType::Integer, ""),
        _ if number => (ColumnType::Decimal, ""),
        _ if date => (ColumnType::Timestamp, "date"),
        _ if datetime => (ColumnType::Timestamp, ""),
        _ => (ColumnType::Text, ""),
    }
}

pub fn infer_columns(table: &ImportTable, driver: DriverKind) -> Vec<TransferColumn> {
    let dates = !matches!(driver, DriverKind::Oracle);
    table
        .columns
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let values = table.rows.iter().filter_map(|row| row[index].clone());
            let (ty, source_type) = infer(values, dates);
            TransferColumn {
                name: name.clone(),
                source_type: source_type.to_string(),
                ty,
                nullable: true,
                primary_key: false,
            }
        })
        .collect()
}

pub fn create_import_sql(
    driver: DriverKind,
    schema: &str,
    table: &str,
    columns: &[TransferColumn],
) -> String {
    create_table_sql(DriverKind::Redis, driver, schema, table, columns)
}

struct ImportRows {
    columns: Vec<Column>,
    rows: Vec<Vec<Value>>,
}

impl ResultSet for ImportRows {
    fn columns(&self) -> &[Column] {
        &self.columns
    }

    fn row_count(&self) -> usize {
        self.rows.len()
    }

    fn value(&self, row: usize, column: usize) -> Value {
        self.rows[row][column].clone()
    }

    fn elapsed(&self) -> Duration {
        Duration::ZERO
    }

    fn statement(&self) -> &str {
        ""
    }
}

fn typed(text: &str, ty: ColumnType) -> Value {
    let text = text.trim();
    match ty {
        ColumnType::Integer | ColumnType::BigInt => text
            .parse::<i64>()
            .map_or_else(|_| Value::Text(text.to_string().into()), Value::Int),
        ColumnType::Decimal => text
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .map_or_else(|| Value::Text(text.to_string().into()), Value::Float),
        ColumnType::Boolean => Value::Bool(text.eq_ignore_ascii_case("true")),
        _ => Value::Text(text.to_string().into()),
    }
}

pub type ImportTarget = (usize, String, Option<ColumnType>);

pub fn import_batch_rows(driver: DriverKind) -> usize {
    match driver {
        DriverKind::Oracle => 1,
        _ => INSERT_BATCH,
    }
}

pub fn import_statements(
    driver: DriverKind,
    schema: &str,
    table: &str,
    data: &ImportTable,
    targets: &[ImportTarget],
) -> Vec<String> {
    let columns = targets
        .iter()
        .map(|(_, name, ty)| Column::new(name, ty.unwrap_or(ColumnType::Text)))
        .collect();
    let rows = data
        .rows
        .iter()
        .map(|row| {
            targets
                .iter()
                .map(|(index, _, ty)| match (&row[*index], ty) {
                    (None, _) => Value::Null,
                    (Some(text), Some(ty)) => typed(text, *ty),
                    (Some(text), None) => Value::Text(text.clone().into()),
                })
                .collect()
        })
        .collect();
    let rows = ImportRows { columns, rows };
    insert_statements(driver, schema, table, &rows, INSERT_BATCH)
}

pub fn match_columns(file: &[String], table: &[Arc<str>]) -> (Vec<ImportTarget>, Vec<String>) {
    let mut matched = Vec::new();
    let mut ignored = Vec::new();
    for (index, name) in file.iter().enumerate() {
        match table
            .iter()
            .find(|column| column.eq_ignore_ascii_case(name.trim()))
        {
            Some(column) => matched.push((index, column.to_string(), None)),
            None => ignored.push(name.clone()),
        }
    }
    (matched, ignored)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delimited_text_handles_quotes_and_line_endings() {
        let table = parse_delimited(
            "id;name;note\r\n1;\"Ana; Paz\";\"said \"\"hi\"\"\nthen left\"\r\n2;Bo;\n\n",
            None,
        );
        assert_eq!(table.columns, vec!["id", "name", "note"]);
        assert_eq!(
            table.rows,
            vec![
                vec![
                    Some(String::from("1")),
                    Some(String::from("Ana; Paz")),
                    Some(String::from("said \"hi\"\nthen left"))
                ],
                vec![Some(String::from("2")), Some(String::from("Bo")), None],
            ]
        );
    }

    #[test]
    fn headers_are_cleaned_and_deduplicated() {
        let table = parse_delimited("name,Name,,a\u{7}b\nx,y,z,w\n", Some(','));
        assert_eq!(table.columns, vec!["name", "Name_2", "column_3", "ab"]);
    }

    #[test]
    fn json_lists_and_lines_become_rows() {
        let table = parse_json(r#"[{"a": 1, "b": "x"}, {"b": null, "c": {"d": true}}]"#).unwrap();
        assert_eq!(table.columns, vec!["a", "b", "c"]);
        assert_eq!(
            table.rows[1],
            vec![None, None, Some(String::from("{\"d\":true}"))]
        );
        let lines = parse_json("{\"a\": 1}\n{\"a\": 2}\n").unwrap();
        assert_eq!(lines.rows.len(), 2);
        assert!(parse_json("[1, 2]").is_err());
    }

    #[test]
    fn column_types_are_guessed_from_every_value() {
        let table = parse_delimited(
            "id,big,price,ok,day,at,code,name\n1,3000000000,9.5,true,2024-01-31,2024-01-31 10:00:00,007,Ana\n2,1,10,false,2024-02-01,2024-02-01T11:30,012,Bo\n",
            None,
        );
        let types: Vec<(ColumnType, String)> = infer_columns(&table, DriverKind::Postgres)
            .into_iter()
            .map(|column| (column.ty, column.source_type))
            .collect();
        assert_eq!(
            types,
            vec![
                (ColumnType::Integer, String::new()),
                (ColumnType::BigInt, String::new()),
                (ColumnType::Decimal, String::new()),
                (ColumnType::Boolean, String::new()),
                (ColumnType::Timestamp, String::from("date")),
                (ColumnType::Timestamp, String::new()),
                (ColumnType::Text, String::new()),
                (ColumnType::Text, String::new()),
            ]
        );
        let sql = create_import_sql(
            DriverKind::Postgres,
            "public",
            "people",
            &infer_columns(&table, DriverKind::Postgres),
        );
        assert!(sql.contains("\"day\" date"), "{sql}");
        assert!(sql.contains("\"price\" numeric"), "{sql}");
        assert!(sql.contains("\"code\" TEXT"), "{sql}");
    }

    #[test]
    fn inserts_quote_values_and_match_existing_columns() {
        let table = parse_delimited("Name,extra\nO'Brien,1\n,2\n", None);
        let (matched, ignored) = match_columns(&table.columns, &[Arc::from("name")]);
        assert_eq!(ignored, vec![String::from("extra")]);
        let statements = import_statements(DriverKind::Postgres, "", "people", &table, &matched);
        assert_eq!(
            statements,
            vec![String::from(
                "INSERT INTO \"people\" (\"name\") VALUES\n('O''Brien'),\n(NULL);"
            )]
        );
    }

    #[test]
    fn spreadsheets_read_the_first_sheet() {
        let mut workbook = rust_xlsxwriter::Workbook::new();
        let sheet = workbook.add_worksheet();
        sheet.write_string(0, 0, "name").unwrap();
        sheet.write_string(0, 1, "amount").unwrap();
        sheet.write_string(0, 2, "day").unwrap();
        sheet.write_string(1, 0, "Ana").unwrap();
        sheet.write_number(1, 1, 12.5).unwrap();
        let day = rust_xlsxwriter::ExcelDateTime::parse_from_str("2024-03-05").unwrap();
        let format = rust_xlsxwriter::Format::new().set_num_format("yyyy-mm-dd");
        sheet
            .write_datetime_with_format(1, 2, &day, &format)
            .unwrap();
        sheet.write_number(2, 1, 3.0).unwrap();
        let bytes = workbook.save_to_buffer().unwrap();
        let table = parse_sheet(bytes).unwrap();
        assert_eq!(table.columns, vec!["name", "amount", "day"]);
        assert_eq!(
            table.rows,
            vec![
                vec![
                    Some(String::from("Ana")),
                    Some(String::from("12.5")),
                    Some(String::from("2024-03-05"))
                ],
                vec![None, Some(String::from("3")), None],
            ]
        );
    }
}
