use std::{
    io,
    ops::Range,
    path::{Path, PathBuf},
};

use domain::{ColumnType, DriverKind, NotificationLevel, ResultSet, Value};
use gpui::AsyncApp;
use rust_xlsxwriter::{ExcelDateTime, Format, Workbook, Worksheet, XlsxError};
use ui::prelude::*;

use crate::{ResultsView, clipboard, format::thousands, rows::RowView};

const SHEET_ROWS: usize = 1_048_575;
const SHEET_COLUMNS: usize = 16_384;
const CELL_TEXT_UNITS: usize = 32_767;
const EXACT_DIGITS: usize = 15;
const EXACT_INT: u64 = 999_999_999_999_999;
const MIN_WIDTH: usize = 6;
const MAX_WIDTH: usize = 60;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ExportFormat {
    Csv,
    Tsv,
    Json,
    SqlInsert,
    Markdown,
    Xlsx,
}

impl ExportFormat {
    pub const ALL: [ExportFormat; 6] = [
        Self::Csv,
        Self::Tsv,
        Self::Xlsx,
        Self::Json,
        Self::SqlInsert,
        Self::Markdown,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Tsv => "TSV",
            Self::Json => "JSON",
            Self::SqlInsert => "SQL INSERT",
            Self::Markdown => "Markdown",
            Self::Xlsx => t("Excel (XLSX)"),
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Tsv => "tsv",
            Self::Json => "json",
            Self::SqlInsert => "sql",
            Self::Markdown => "md",
            Self::Xlsx => "xlsx",
        }
    }

    pub const fn icon(self) -> IconName {
        match self {
            Self::Csv | Self::Tsv => IconName::FileText,
            Self::Json => IconName::Braces,
            Self::SqlInsert => IconName::Database,
            Self::Markdown => IconName::FileCode,
            Self::Xlsx => IconName::Table2,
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
                    t("Export failed"),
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
                Some(rows) => ui::tf("{} rows written to {}", &[&thousands(rows), &target]),
                None => ui::tf("Written to {}", &[&target]),
            };
            session::notify(cx, NotificationLevel::Success, t("Export finished"), body);
        }
        Err(error) => session::notify(
            cx,
            NotificationLevel::Error,
            t("Export failed"),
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
    save_bytes_as(name, text.into_bytes(), cx);
}

pub(crate) fn save_bytes_as(name: String, text: Vec<u8>, cx: &mut App) {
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
        let driver = self.driver(cx).map(|(_, driver)| driver);
        let rows = self.all_rows();
        let name = format!(
            "{}.{}",
            clipboard::file_stem(result.statement()),
            format.extension()
        );
        let label = SharedString::from(ui::tf("Exporting {}…", &[&format.label()]));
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
                    write_export(result.as_ref(), &columns, &rows, format, driver, &path)
                        .map(|()| path)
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

pub async fn pick_export_path(name: &str, cx: &mut AsyncApp) -> Option<PathBuf> {
    pick_path(name, cx).await
}

pub fn export_display_path(path: &Path) -> String {
    display_path(path)
}

pub fn write_result_file(
    result: &dyn ResultSet,
    extension: &str,
    driver: Option<DriverKind>,
    path: &Path,
) -> io::Result<()> {
    let format = ExportFormat::ALL
        .into_iter()
        .find(|format| format.extension() == extension)
        .ok_or_else(|| io::Error::other(format!("Unknown export format {extension}")))?;
    let cols: Vec<usize> = (0..result.columns().len()).collect();
    let rows = RowView::all(result.row_count());
    write_export(result, &cols, &rows, format, driver, path)
}

fn write_export(
    result: &dyn ResultSet,
    cols: &[usize],
    rows: &RowView,
    format: ExportFormat,
    driver: Option<DriverKind>,
    path: &Path,
) -> io::Result<()> {
    match clipboard::export_text(result, cols, rows, format, driver) {
        Some(text) => std::fs::write(path, text),
        None => write_xlsx(result, cols, rows, path),
    }
}

pub(crate) fn write_xlsx(
    result: &dyn ResultSet,
    cols: &[usize],
    rows: &RowView,
    path: &Path,
) -> io::Result<()> {
    workbook(result, cols, rows)
        .and_then(|mut workbook| workbook.save(path))
        .map_err(io::Error::other)
}

struct Styles {
    header: Format,
    date: Format,
    datetime: Format,
    precise: Format,
    time: Format,
}

impl Styles {
    fn new() -> Self {
        Self {
            header: Format::new().set_bold(),
            date: Format::new().set_num_format("yyyy-mm-dd"),
            datetime: Format::new().set_num_format("yyyy-mm-dd hh:mm:ss"),
            precise: Format::new().set_num_format("yyyy-mm-dd hh:mm:ss.000"),
            time: Format::new().set_num_format("hh:mm:ss"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stamp {
    Date,
    DateTime,
    Precise,
    Time,
}

impl Stamp {
    fn style(self, styles: &Styles) -> &Format {
        match self {
            Self::Date => &styles.date,
            Self::DateTime => &styles.datetime,
            Self::Precise => &styles.precise,
            Self::Time => &styles.time,
        }
    }

    const fn width(self) -> usize {
        match self {
            Self::Date => 10,
            Self::DateTime => 19,
            Self::Precise => 23,
            Self::Time => 8,
        }
    }
}

fn workbook(result: &dyn ResultSet, cols: &[usize], rows: &RowView) -> Result<Workbook, XlsxError> {
    let cols = &cols[..cols.len().min(SHEET_COLUMNS)];
    let styles = Styles::new();
    let mut workbook = Workbook::new();
    let sheets = rows.len.div_ceil(SHEET_ROWS).max(1);
    for sheet_ix in 0..sheets {
        let start = sheet_ix * SHEET_ROWS;
        let range = start..(start + SHEET_ROWS).min(rows.len);
        let sheet = workbook.add_worksheet();
        if sheets > 1 {
            sheet.set_name(format!("Results {}", sheet_ix + 1))?;
        } else {
            sheet.set_name(t("Results"))?;
        }
        write_sheet(sheet, result, cols, rows, range, &styles)?;
    }
    Ok(workbook)
}

fn write_sheet(
    sheet: &mut Worksheet,
    result: &dyn ResultSet,
    cols: &[usize],
    rows: &RowView,
    range: Range<usize>,
    styles: &Styles,
) -> Result<(), XlsxError> {
    let columns = result.columns();
    let types: Vec<ColumnType> = cols
        .iter()
        .map(|col| {
            columns
                .get(*col)
                .map_or(ColumnType::Text, |column| column.ty)
        })
        .collect();
    let mut widths = Vec::with_capacity(cols.len());
    for (ix, col) in cols.iter().enumerate() {
        let name = columns.get(*col).map_or("", |column| &column.name);
        sheet.write_string_with_format(0, ix as u16, cell_text(name), &styles.header)?;
        widths.push(name.chars().count() + 3);
    }
    let count = range.len();
    for (offset, row) in range.enumerate() {
        let data_row = rows.data_row(row);
        let line = offset as u32 + 1;
        for (ix, col) in cols.iter().enumerate() {
            let value = result.value(data_row, *col);
            let width = write_cell(sheet, line, ix as u16, types[ix], value, styles)?;
            widths[ix] = widths[ix].max(width);
        }
    }
    for (ix, width) in widths.into_iter().enumerate() {
        sheet.set_column_width(ix as u16, width.clamp(MIN_WIDTH, MAX_WIDTH) as f64 + 1.0)?;
    }
    sheet.set_freeze_panes(1, 0)?;
    if !cols.is_empty() {
        sheet.autofilter(0, 0, count as u32, cols.len() as u16 - 1)?;
    }
    Ok(())
}

fn write_cell(
    sheet: &mut Worksheet,
    row: u32,
    col: u16,
    ty: ColumnType,
    value: Value,
    styles: &Styles,
) -> Result<usize, XlsxError> {
    match value {
        Value::Null => Ok(0),
        Value::Bool(value) => {
            sheet.write_boolean(row, col, value)?;
            Ok(5)
        }
        Value::Int(value) if value.unsigned_abs() <= EXACT_INT => {
            sheet.write_number(row, col, value as f64)?;
            Ok(value.to_string().len())
        }
        Value::Float(value) if value.is_finite() => {
            sheet.write_number(row, col, value)?;
            Ok(value.to_string().len().min(12))
        }
        Value::Int(value) => write_text(sheet, row, col, &value.to_string()),
        Value::Float(value) => write_text(sheet, row, col, &value.to_string()),
        Value::Text(text) => {
            if ty == ColumnType::Timestamp
                && let Some((stamp, kind)) = parse_stamp(&text)
            {
                sheet.write_datetime_with_format(row, col, &stamp, kind.style(styles))?;
                return Ok(kind.width());
            }
            if ty.is_numeric()
                && let Some(number) = exact_number(text.trim())
            {
                sheet.write_number(row, col, number)?;
                return Ok(text.trim().len());
            }
            write_text(sheet, row, col, &text)
        }
    }
}

fn write_text(sheet: &mut Worksheet, row: u32, col: u16, text: &str) -> Result<usize, XlsxError> {
    let text = cell_text(text);
    sheet.write_string(row, col, text)?;
    Ok(text
        .lines()
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0))
}

fn cell_text(text: &str) -> &str {
    let mut units = 0;
    for (ix, ch) in text.char_indices() {
        units += ch.len_utf16();
        if units > CELL_TEXT_UNITS {
            return &text[..ix];
        }
    }
    text
}

fn exact_number(text: &str) -> Option<f64> {
    let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let plain = !whole.is_empty()
        && whole
            .bytes()
            .chain(fraction.bytes())
            .all(|byte| byte.is_ascii_digit());
    if !plain {
        return None;
    }
    let whole = whole.trim_start_matches('0');
    let fraction = fraction.trim_end_matches('0');
    let significant = if whole.is_empty() {
        fraction.trim_start_matches('0').len()
    } else {
        whole.len() + fraction.len()
    };
    if significant > EXACT_DIGITS {
        return None;
    }
    text.parse().ok()
}

fn digits(text: &str, len: Range<usize>) -> Option<u16> {
    if !len.contains(&text.len()) || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn parse_date(text: &str) -> Option<ExcelDateTime> {
    let mut parts = text.split('-');
    let year = digits(parts.next()?, 4..5)?;
    let month = digits(parts.next()?, 1..3)?;
    let day = digits(parts.next()?, 1..3)?;
    if parts.next().is_some() {
        return None;
    }
    ExcelDateTime::from_ymd(year, month as u8, day as u8).ok()
}

fn parse_time(text: &str) -> Option<(u16, u8, f64, bool)> {
    let mut parts = text.split(':');
    let hour = digits(parts.next()?, 1..3)?;
    let min = digits(parts.next()?, 2..3)?;
    let (sec, fraction) = match parts.next() {
        None => (0.0, false),
        Some(sec) => {
            let (whole, fraction) = sec.split_once('.').unwrap_or((sec, ""));
            digits(whole, 2..3)?;
            if !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            (
                sec.parse::<f64>().ok()?,
                !fraction.trim_end_matches('0').is_empty(),
            )
        }
    };
    if parts.next().is_some() || hour > 23 || min > 59 || sec >= 60.0 {
        return None;
    }
    Some((hour, min as u8, sec, fraction))
}

fn strip_utc(text: &str) -> &str {
    let text = text.trim();
    ["Z", "+00:00", "+0000", "+00", "UTC"]
        .iter()
        .find_map(|suffix| text.strip_suffix(suffix))
        .map_or(text, str::trim_end)
}

fn parse_stamp(text: &str) -> Option<(ExcelDateTime, Stamp)> {
    let text = strip_utc(text);
    match text.split_once([' ', 'T']) {
        Some((date, time)) => {
            let (hour, min, sec, fraction) = parse_time(time)?;
            let stamp = parse_date(date)?.and_hms(hour, min, sec).ok()?;
            let kind = if fraction {
                Stamp::Precise
            } else {
                Stamp::DateTime
            };
            Some((stamp, kind))
        }
        None if text.contains('-') => Some((parse_date(text)?, Stamp::Date)),
        None => {
            let (hour, min, sec, _) = parse_time(text)?;
            Some((ExcelDateTime::from_hms(hour, min, sec).ok()?, Stamp::Time))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{borrow::Cow, time::Duration};

    use domain::Column;

    use super::*;

    struct Fixture {
        columns: Vec<Column>,
        rows: Vec<Vec<Value>>,
    }

    impl ResultSet for Fixture {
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
            "select * from people"
        }
    }

    fn text(value: &'static str) -> Value {
        Value::Text(Cow::Borrowed(value))
    }

    fn fixture() -> Fixture {
        Fixture {
            columns: vec![
                Column::new("id", ColumnType::BigInt),
                Column::new("name", ColumnType::Text),
                Column::new("active", ColumnType::Boolean),
                Column::new("balance", ColumnType::Decimal),
                Column::new("created_at", ColumnType::Timestamp),
                Column::new("meta", ColumnType::Json),
                Column::new("score", ColumnType::Integer),
            ],
            rows: vec![
                vec![
                    Value::Int(1),
                    text("Ada"),
                    Value::Bool(true),
                    text("1234.50"),
                    text("2024-03-01 12:30:45.123"),
                    text("{\"a\":1}"),
                    Value::Float(f64::NAN),
                ],
                vec![
                    Value::Int(i64::MAX),
                    Value::Null,
                    Value::Bool(false),
                    text("12345678901234567890.5"),
                    text("2024-03-01T12:30:45+02:00"),
                    Value::Null,
                    Value::Float(2.5),
                ],
            ],
        }
    }

    #[test]
    fn writes_xlsx_archive() {
        let dir = std::env::temp_dir().join(format!("cryo-results-xlsx-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("people.xlsx");
        let result = fixture();
        let mut rows = RowView::default();
        rows.len = result.rows.len();
        write_export(
            &result,
            &[0, 1, 2, 3, 4, 5, 6],
            &rows,
            ExportFormat::Xlsx,
            None,
            &path,
        )
        .unwrap();
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert!(!bytes.is_empty());
        assert!(bytes.starts_with(b"PK\x03\x04"));
    }

    #[test]
    fn parses_timestamps_strictly() {
        assert_eq!(
            parse_stamp("2024-03-01").map(|(_, kind)| kind),
            Some(Stamp::Date)
        );
        assert_eq!(
            parse_stamp("2024-03-01 12:30:45").map(|(_, kind)| kind),
            Some(Stamp::DateTime)
        );
        assert_eq!(
            parse_stamp("2024-03-01T12:30:45.250Z").map(|(_, kind)| kind),
            Some(Stamp::Precise)
        );
        assert_eq!(
            parse_stamp("2024-03-01 12:30:45 +00:00").map(|(_, kind)| kind),
            Some(Stamp::DateTime)
        );
        assert_eq!(
            parse_stamp("12:30:45").map(|(_, kind)| kind),
            Some(Stamp::Time)
        );
        assert!(parse_stamp("2024-03-01 12:30:45+02:00").is_none());
        assert!(parse_stamp("1 day 02:00:00").is_none());
        assert!(parse_stamp("0099-01-01").is_none());
        assert!(parse_stamp("2024-13-01").is_none());
    }

    #[test]
    fn keeps_numbers_exact() {
        assert_eq!(exact_number("1234.50"), Some(1234.5));
        assert_eq!(exact_number("-0.000123"), Some(-0.000123));
        assert_eq!(exact_number("12345678901234567890.5"), None);
        assert_eq!(exact_number("1e5"), None);
        assert_eq!(exact_number("NaN"), None);
    }

    #[test]
    fn truncates_long_text() {
        let long = "é".repeat(CELL_TEXT_UNITS + 10);
        assert_eq!(cell_text(&long).chars().count(), CELL_TEXT_UNITS);
        assert_eq!(cell_text("short"), "short");
    }
}
