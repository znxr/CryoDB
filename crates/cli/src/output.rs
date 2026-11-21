use std::io::{self, IsTerminal, Write};

use domain::Value;
use serde_json::{Map, Value as Json, json};

use crate::{
    args::{Format, OutputArgs},
    error::CliError,
};

const CELL_WIDTH: usize = 60;
pub const DEFAULT_MAX_ROWS: usize = 1_000;

pub struct Printer {
    pub format: Format,
    pub header: bool,
    color: bool,
    pub max_rows: Option<usize>,
}

pub struct Grid {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    pub blank_nulls: bool,
}

impl Grid {
    pub fn new(columns: &[&str]) -> Self {
        Self {
            columns: columns.iter().map(|name| name.to_string()).collect(),
            rows: Vec::new(),
            blank_nulls: true,
        }
    }

    pub fn push(&mut self, row: Vec<Value>) {
        self.rows.push(row);
    }

    pub fn objects(&self) -> Json {
        Json::Array(
            self.rows
                .iter()
                .map(|row| row_object(&self.columns, row))
                .collect(),
        )
    }
}

pub fn text(value: impl Into<String>) -> Value {
    Value::Text(value.into().into())
}

pub fn optional(value: Option<impl Into<String>>) -> Value {
    value.map(text).unwrap_or(Value::Null)
}

impl Printer {
    pub fn new(args: &OutputArgs) -> Self {
        let terminal = io::stdout().is_terminal();
        let format = match (args.json, args.format) {
            (true, _) => Format::Json,
            (false, Some(format)) => format,
            (false, None) if terminal => Format::Table,
            (false, None) => Format::Json,
        };
        let color = terminal
            && !args.no_color
            && std::env::var_os("NO_COLOR").is_none_or(|value| value.is_empty());
        let max_rows = match args.max_rows {
            Some(0) => None,
            Some(limit) => Some(limit),
            None => Some(DEFAULT_MAX_ROWS),
        };
        Self {
            format,
            header: !args.no_header,
            color,
            max_rows,
        }
    }

    pub fn color(&self) -> bool {
        self.color
    }

    pub fn with_format(&self, format: Format) -> Self {
        Self {
            format,
            header: self.header,
            color: self.color,
            max_rows: self.max_rows,
        }
    }

    pub fn is_json(&self) -> bool {
        self.format == Format::Json
    }

    pub fn is_structured(&self) -> bool {
        matches!(self.format, Format::Json | Format::Ndjson)
    }

    pub fn json(&self, value: &Json) -> Result<(), CliError> {
        let mut out = io::stdout().lock();
        let text = if self.format == Format::Json && io::stdout().is_terminal() {
            serde_json::to_string_pretty(value)
        } else {
            serde_json::to_string(value)
        }
        .map_err(|error| CliError::general(error.to_string()))?;
        writeln!(out, "{text}").map_err(write_error)
    }

    pub fn ok(&self, data: Json) -> Result<(), CliError> {
        let mut envelope = json!({ "ok": true });
        if let (Json::Object(fields), Json::Object(extra)) = (&mut envelope, data) {
            fields.extend(extra);
        }
        self.json(&envelope)
    }

    pub fn line(&self, text: &str) -> Result<(), CliError> {
        writeln!(io::stdout().lock(), "{}", safe(text)).map_err(write_error)
    }

    pub fn styled(&self, text: &str) -> Result<(), CliError> {
        writeln!(io::stdout().lock(), "{text}").map_err(write_error)
    }

    pub fn note(&self, text: &str) {
        let text = safe(text);
        let mut err = io::stderr().lock();
        let _ = if self.color {
            writeln!(err, "\x1b[2m{text}\x1b[0m")
        } else {
            writeln!(err, "{text}")
        };
    }

    pub fn dim(&self, text: &str) -> String {
        let text = safe(text);
        if self.color {
            format!("\x1b[2m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }

    pub fn bold(&self, text: &str) -> String {
        let text = safe(text);
        if self.color {
            format!("\x1b[1m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }

    pub fn error(&self, error: &CliError) {
        if self.is_structured() {
            let _ = self.json(&json!({ "ok": false, "error": error.json() }));
            return;
        }
        let mut err = io::stderr().lock();
        let label = if self.color {
            "\x1b[1;31merror:\x1b[0m"
        } else {
            "error:"
        };
        let _ = writeln!(err, "{label} {}", safe(&error.message));
        if let Some(hint) = error.hint.as_deref().map(safe) {
            let _ = if self.color {
                writeln!(err, "\x1b[2mhint: {hint}\x1b[0m")
            } else {
                writeln!(err, "hint: {hint}")
            };
        }
    }

    pub fn grid(&self, grid: &Grid) -> Result<(), CliError> {
        match self.format {
            Format::Json => self.ok(json!({ "rows": grid.objects() })),
            Format::Ndjson => {
                let mut out = io::stdout().lock();
                for row in &grid.rows {
                    let line = serde_json::to_string(&row_object(&grid.columns, row))
                        .map_err(|error| CliError::general(error.to_string()))?;
                    writeln!(out, "{line}").map_err(write_error)?;
                }
                Ok(())
            }
            Format::Csv => self.delimited(grid, b','),
            Format::Tsv => self.delimited(grid, b'\t'),
            Format::Markdown => self.markdown(grid),
            Format::Table => self.table(grid),
        }
    }

    fn delimited(&self, grid: &Grid, delimiter: u8) -> Result<(), CliError> {
        let mut writer = csv::WriterBuilder::new()
            .delimiter(delimiter)
            .from_writer(io::stdout().lock());
        let failed = |error: csv::Error| CliError::general(error.to_string());
        let terminal = io::stdout().is_terminal();
        let shown = |text: String| if terminal { safe(&text) } else { text };
        if self.header {
            writer
                .write_record(grid.columns.iter().map(|name| shown(name.clone())))
                .map_err(failed)?;
        }
        for row in &grid.rows {
            writer
                .write_record(row.iter().map(|value| match value {
                    Value::Null => String::new(),
                    value => shown(plain(value)),
                }))
                .map_err(failed)?;
        }
        writer.flush().map_err(write_error)
    }

    fn markdown(&self, grid: &Grid) -> Result<(), CliError> {
        let escape = |text: &str| flat(text).replace('|', "\\|");
        let mut out = io::stdout().lock();
        if self.header {
            let names: Vec<_> = grid.columns.iter().map(|name| escape(name)).collect();
            writeln!(out, "| {} |", names.join(" | ")).map_err(write_error)?;
            let rule: Vec<_> = grid.columns.iter().map(|_| "---").collect();
            writeln!(out, "| {} |", rule.join(" | ")).map_err(write_error)?;
        }
        for row in &grid.rows {
            let cells: Vec<_> = row.iter().map(|value| escape(&plain(value))).collect();
            writeln!(out, "| {} |", cells.join(" | ")).map_err(write_error)?;
        }
        Ok(())
    }

    fn table(&self, grid: &Grid) -> Result<(), CliError> {
        let cells: Vec<Vec<String>> = grid
            .rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|value| match value {
                        Value::Null if grid.blank_nulls => String::new(),
                        value => clip(&flat(&plain(value))),
                    })
                    .collect()
            })
            .collect();
        let mut widths: Vec<usize> = grid
            .columns
            .iter()
            .map(|name| {
                if self.header {
                    width(&clip(&flat(name)))
                } else {
                    0
                }
            })
            .collect();
        for row in &cells {
            for (ix, cell) in row.iter().enumerate() {
                if let Some(slot) = widths.get_mut(ix) {
                    *slot = (*slot).max(width(cell));
                }
            }
        }
        let mut out = io::stdout().lock();
        if self.header && !grid.columns.is_empty() {
            let names: Vec<_> = grid
                .columns
                .iter()
                .zip(&widths)
                .map(|(name, width)| self.bold(&pad(&clip(&flat(name)), *width, false)))
                .collect();
            writeln!(out, "{}", names.join("  ").trim_end()).map_err(write_error)?;
            let rule: Vec<_> = widths.iter().map(|width| "─".repeat(*width)).collect();
            writeln!(out, "{}", self.dim(&rule.join("  "))).map_err(write_error)?;
        }
        for (row, values) in cells.iter().zip(&grid.rows) {
            let line: Vec<_> = row
                .iter()
                .zip(values)
                .zip(&widths)
                .map(|((cell, value), width)| {
                    let numeric = matches!(value, Value::Int(_) | Value::Float(_));
                    let padded = pad(cell, *width, numeric);
                    if matches!(value, Value::Null) {
                        self.dim(&padded)
                    } else {
                        padded
                    }
                })
                .collect();
            writeln!(out, "{}", line.join("  ").trim_end()).map_err(write_error)?;
        }
        Ok(())
    }
}

pub fn value_json(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(flag) => Json::Bool(*flag),
        Value::Int(number) => Json::from(*number),
        Value::Float(number) => serde_json::Number::from_f64(*number)
            .map(Json::Number)
            .unwrap_or_else(|| Json::String(number.to_string())),
        Value::Text(text) => Json::String(text.to_string()),
    }
}

pub fn row_object(columns: &[String], row: &[Value]) -> Json {
    let mut object = Map::with_capacity(columns.len());
    for (ix, value) in row.iter().enumerate() {
        let name = columns
            .get(ix)
            .cloned()
            .unwrap_or_else(|| format!("column_{}", ix + 1));
        let key = if object.contains_key(&name) {
            format!("{name}_{}", ix + 1)
        } else {
            name
        };
        object.insert(key, value_json(value));
    }
    Json::Object(object)
}

pub fn plain(value: &Value) -> String {
    match value {
        Value::Null => String::from("NULL"),
        Value::Bool(flag) => flag.to_string(),
        Value::Int(number) => number.to_string(),
        Value::Float(number) => number.to_string(),
        Value::Text(text) => text.to_string(),
    }
}

pub fn safe(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '\n' | '\t' => ch,
            ch if ch.is_control() => '·',
            ch => ch,
        })
        .collect()
}

fn flat(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '\n' | '\r' => '⏎',
            '\t' => ' ',
            ch if ch.is_control() => '·',
            ch => ch,
        })
        .collect()
}

fn width(text: &str) -> usize {
    text.chars().count()
}

fn clip(text: &str) -> String {
    if width(text) <= CELL_WIDTH {
        return text.to_string();
    }
    let mut clipped: String = text.chars().take(CELL_WIDTH - 1).collect();
    clipped.push('…');
    clipped
}

fn pad(text: &str, width: usize, right: bool) -> String {
    let fill = width.saturating_sub(self::width(text));
    if right {
        format!("{}{text}", " ".repeat(fill))
    } else {
        format!("{text}{}", " ".repeat(fill))
    }
}

pub fn create_private(path: &std::path::Path) -> io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

pub fn write_error(error: io::Error) -> CliError {
    if error.kind() == io::ErrorKind::BrokenPipe {
        std::process::exit(0);
    }
    CliError::general(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_keeps_types_and_renames_duplicate_columns() {
        let columns = vec![
            String::from("id"),
            String::from("id"),
            String::from("ratio"),
        ];
        let row = vec![Value::Int(1), Value::Null, Value::Float(f64::NAN)];
        assert_eq!(
            row_object(&columns, &row),
            json!({ "id": 1, "id_2": null, "ratio": "NaN" })
        );
    }

    #[test]
    fn escape_sequences_from_the_database_never_reach_the_terminal() {
        let hostile = "a\x1b]52;c;ZWNobyBoaQ==\x07b\u{9b}31mc\nd";
        let cleaned = safe(hostile);
        assert!(!cleaned.chars().any(|ch| ch.is_control() && ch != '\n'));
        assert!(cleaned.ends_with("c\nd"));
        assert!(!flat(hostile).chars().any(char::is_control));
    }

    #[test]
    fn table_cells_stay_on_one_line_and_are_clipped() {
        assert_eq!(flat("a\nb\tc"), "a⏎b c");
        let long = "x".repeat(100);
        assert_eq!(width(&clip(&long)), CELL_WIDTH);
        assert!(clip(&long).ends_with('…'));
    }
}
