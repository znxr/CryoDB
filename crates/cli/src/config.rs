use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::error::CliError;

pub const FILE: &str = "cli.json";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CliConfig {
    pub connection: Option<String>,
    pub format: Option<String>,
    pub max_rows: Option<usize>,
    pub timeout: Option<u64>,
}

impl CliConfig {
    pub fn path(dir: &Path) -> PathBuf {
        dir.join(FILE)
    }

    pub fn load(dir: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(Self::path(dir)) else {
            return Self::default();
        };
        let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(&text) else {
            return Self::default();
        };
        let text_field = |key: &str| {
            fields
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        Self {
            connection: text_field("connection"),
            format: text_field("format"),
            max_rows: fields
                .get("max_rows")
                .and_then(Value::as_u64)
                .and_then(|value| usize::try_from(value).ok()),
            timeout: fields
                .get("timeout")
                .and_then(Value::as_u64)
                .filter(|value| *value > 0),
        }
    }

    pub fn save(&self, dir: &Path) -> Result<(), CliError> {
        let mut fields = Map::new();
        if let Some(connection) = &self.connection {
            fields.insert(String::from("connection"), Value::from(connection.as_str()));
        }
        if let Some(format) = &self.format {
            fields.insert(String::from("format"), Value::from(format.as_str()));
        }
        if let Some(max_rows) = self.max_rows {
            fields.insert(String::from("max_rows"), Value::from(max_rows));
        }
        if let Some(timeout) = self.timeout {
            fields.insert(String::from("timeout"), Value::from(timeout));
        }
        let text = serde_json::to_string_pretty(&Value::Object(fields))
            .map_err(|error| CliError::general(error.to_string()))?;
        let path = Self::path(dir);
        let staged = path.with_extension("json.tmp");
        crate::output::create_private(&staged)
            .and_then(|mut file| {
                std::io::Write::write_all(&mut file, format!("{text}\n").as_bytes())
            })
            .and_then(|()| std::fs::rename(&staged, &path))
            .map_err(|error| {
                CliError::general(format!("Could not write {}: {error}", path.display()))
            })
    }
}

fn env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

pub fn apply(
    config: &CliConfig,
    target: &mut crate::args::TargetArgs,
    output: &mut crate::args::OutputArgs,
) -> Result<(), CliError> {
    use clap::ValueEnum;
    if target.connection.is_none() && target.url.is_none() && target.file.is_none() {
        target.connection =
            env(crate::target::CONNECTION_ENV).or_else(|| config.connection.clone());
    }
    if target.timeout.is_none() {
        target.timeout = match env("CRYO_TIMEOUT") {
            Some(value) => Some(value.parse().ok().filter(|secs| *secs > 0).ok_or_else(|| {
                CliError::usage(format!(
                    "CRYO_TIMEOUT must be a number of seconds, not \"{value}\"."
                ))
            })?),
            None => config.timeout,
        };
    }
    if output.max_rows.is_none() {
        output.max_rows = match env("CRYO_MAX_ROWS") {
            Some(value) => Some(value.parse().map_err(|_| {
                CliError::usage(format!("CRYO_MAX_ROWS must be a number, not \"{value}\"."))
            })?),
            None => config.max_rows,
        };
    }
    if output.format.is_none()
        && !output.json
        && let Some(value) = env("CRYO_FORMAT").or_else(|| config.format.clone())
    {
        output.format = Some(crate::args::Format::from_str(&value, true).map_err(|_| {
            CliError::usage(format!("Unknown output format \"{value}\"."))
                .with_hint("Use table, json, ndjson, csv, tsv or markdown.")
        })?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_loads_the_defaults() {
        let dir = std::env::temp_dir().join(format!("cryo-cli-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config = CliConfig {
            connection: Some(String::from("shop")),
            format: Some(String::from("csv")),
            max_rows: Some(50),
            timeout: Some(30),
        };
        config.save(&dir).unwrap();
        assert_eq!(CliConfig::load(&dir), config);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_broken_file_means_no_defaults() {
        let dir = std::env::temp_dir().join(format!("cryo-cli-broken-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(CliConfig::path(&dir), "{ not json").unwrap();
        assert_eq!(CliConfig::load(&dir), CliConfig::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
