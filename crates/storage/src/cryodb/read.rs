use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{self, BufRead, BufReader};

use crate::ai_config::{AiProviderConfig, providers};
use crate::history::{MAX_STATEMENT_CHARS, truncate_chars};
use crate::secrets::{SecretBackend, SecretError};

use super::convert;
use super::legacy::{self, LegacyConnection, LegacyHistoryRecord, LegacyStore};
use super::{
    CryoDbSnapshot, CryoDbSource, ImportedAi, ImportedAiProvider, ImportedConnection,
    ImportedHistory,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Profile,
    Favorite,
    Recent(usize),
}

struct SecretReader<'a> {
    backend: &'a dyn SecretBackend,
    unavailable: Option<String>,
}

impl SecretReader<'_> {
    fn read(&mut self, services: &[&str], accounts: &[String]) -> Option<String> {
        if self.unavailable.is_some() {
            return None;
        }
        for service in services {
            for account in accounts {
                match self.backend.read(service, account) {
                    Ok(Some(secret)) if !secret.trim().is_empty() => return Some(secret),
                    Ok(_) => {}
                    Err(SecretError::Unavailable(reason)) => {
                        self.unavailable = Some(reason);
                        return None;
                    }
                    Err(SecretError::Rejected(_)) => {}
                }
            }
        }
        None
    }
}

pub fn read_snapshot(
    source: &CryoDbSource,
    secrets: &dyn SecretBackend,
    history_limit: usize,
) -> CryoDbSnapshot {
    let mut snapshot = CryoDbSnapshot::default();
    let mut reader = SecretReader {
        backend: secrets,
        unavailable: None,
    };
    read_connections(source, &mut reader, &mut snapshot);
    read_settings(source, &mut reader, &mut snapshot);
    read_history(source, history_limit, &mut snapshot);
    if let Some(reason) = reader.unavailable {
        snapshot.issues.push(format!(
            "could not read CryoDB secrets from the system keyring: {reason}"
        ));
    }
    snapshot
}

fn read_text(source: &CryoDbSource, name: &str, issues: &mut Vec<String>) -> Option<String> {
    let path = source.file(name);
    match std::fs::read_to_string(&path) {
        Ok(contents) => Some(contents),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => {
            issues.push(format!("could not read {}: {error}", path.display()));
            None
        }
    }
}

fn read_connections(
    source: &CryoDbSource,
    reader: &mut SecretReader,
    snapshot: &mut CryoDbSnapshot,
) {
    let Some(contents) = read_text(source, legacy::CONNECTIONS_FILE, &mut snapshot.issues) else {
        return;
    };
    let store: LegacyStore = match toml::from_str(&contents) {
        Ok(store) => store,
        Err(error) => {
            snapshot.issues.push(format!(
                "{} is not valid: {error}",
                legacy::CONNECTIONS_FILE
            ));
            return;
        }
    };

    let origins = store
        .profiles
        .into_iter()
        .map(|value| (value, Origin::Profile))
        .chain(
            store
                .favorites
                .into_iter()
                .map(|value| (value, Origin::Favorite)),
        )
        .chain(
            store
                .recents
                .into_iter()
                .enumerate()
                .map(|(rank, value)| (value, Origin::Recent(rank))),
        );

    let mut merged: Vec<(LegacyConnection, ImportedConnection)> = Vec::new();
    let mut by_key: HashMap<String, usize> = HashMap::new();
    let mut skipped = 0;
    let mut unsupported = std::collections::HashSet::new();
    for (value, origin) in origins {
        let Ok(legacy) = value.try_into::<LegacyConnection>() else {
            skipped += 1;
            continue;
        };
        let legacy = legacy.normalized();
        if !legacy.is_valid() {
            skipped += 1;
            continue;
        }
        let Some(connection) = convert::connection(&legacy) else {
            if unsupported.insert(legacy.profile_label()) {
                snapshot.unsupported_connections += 1;
            }
            snapshot.issues.push(format!(
                "skipped CryoDB connection \"{}\": unsupported driver \"{}\"",
                legacy.profile_label(),
                legacy.driver
            ));
            continue;
        };
        let key = legacy.secret_accounts().remove(0);
        let index = match by_key.get(&key) {
            Some(index) => *index,
            None => {
                by_key.insert(key, merged.len());
                let imported = ImportedConnection {
                    connection,
                    password: None,
                    recent_rank: None,
                    labels: Vec::new(),
                };
                merged.push((legacy.clone(), imported));
                merged.len() - 1
            }
        };
        let (stored_legacy, imported) = &mut merged[index];
        if stored_legacy.name.is_empty() && !legacy.name.is_empty() {
            stored_legacy.name = legacy.name.clone();
            imported.connection.name = legacy.name.clone();
        }
        if stored_legacy.password.is_empty() && !legacy.password.is_empty() {
            stored_legacy.password = legacy.password.clone();
        }
        for tag in &legacy.tags {
            if !imported.connection.tags.contains(tag) {
                imported.connection.tags.push(tag.clone());
            }
        }
        match origin {
            Origin::Favorite => imported.connection.favorite = true,
            Origin::Recent(rank) => {
                imported.recent_rank = Some(imported.recent_rank.map_or(rank, |r| r.min(rank)));
            }
            Origin::Profile => {}
        }
        for label in [legacy.profile_label(), legacy.display_label()] {
            if !label.is_empty() && !imported.labels.contains(&label) {
                imported.labels.push(label);
            }
        }
    }

    if skipped > 0 {
        snapshot.issues.push(format!(
            "skipped {skipped} incomplete CryoDB connection entries"
        ));
    }

    for (legacy, mut imported) in merged {
        imported.password = if legacy.password.is_empty() {
            reader.read(
                &[
                    legacy::CONNECTION_SERVICE,
                    legacy::LEGACY_CONNECTION_SERVICE,
                ],
                &legacy.secret_accounts(),
            )
        } else {
            Some(legacy.password)
        };
        snapshot.connections.push(imported);
    }
}

fn string(table: &toml::Table, key: &str) -> Option<String> {
    table
        .get(key)
        .and_then(toml::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn provider_config(table: &toml::Table, prefix: &str) -> AiProviderConfig {
    AiProviderConfig {
        base_url: string(table, &format!("{prefix}_endpoint")),
        model: string(table, &format!("{prefix}_model")),
        extra: Default::default(),
    }
}

fn read_settings(source: &CryoDbSource, reader: &mut SecretReader, snapshot: &mut CryoDbSnapshot) {
    let Some(contents) = read_text(source, legacy::SETTINGS_FILE, &mut snapshot.issues) else {
        return;
    };
    let table: toml::Table = match toml::from_str(&contents) {
        Ok(table) => table,
        Err(error) => {
            snapshot
                .issues
                .push(format!("{} is not valid: {error}", legacy::SETTINGS_FILE));
            return;
        }
    };

    if let Some(queries) = table.get("saved_queries").and_then(toml::Value::as_array) {
        snapshot.saved_queries = queries
            .iter()
            .filter_map(toml::Value::as_str)
            .filter(|query| !query.trim().is_empty())
            .map(str::to_string)
            .collect();
    }

    snapshot.ai = read_ai(&table, reader);
}

fn read_ai(table: &toml::Table, reader: &mut SecretReader) -> ImportedAi {
    let mut ai = ImportedAi::default();
    let Some(main) = string(table, "ai_provider").map(|p| convert::ai_provider_slug(&p)) else {
        return ai;
    };
    let mut config = provider_config(table, "ai");
    if main == providers::LOCAL_CLI {
        for (key, field) in [("command", "ai_cli_command"), ("effort", "ai_cli_effort")] {
            if let Some(value) = string(table, field) {
                config.extra.insert(key.into(), value);
            }
        }
        config.model = string(table, "ai_cli_model").or(config.model);
    }
    let api_key = string(table, "ai_api_key").or_else(|| {
        reader.read(
            &[legacy::SETTINGS_SERVICE, legacy::LEGACY_SETTINGS_SERVICE],
            &[legacy::AI_KEY_ACCOUNT.to_string()],
        )
    });
    ai.active_provider = Some(main.into());
    ai.providers.push(ImportedAiProvider {
        provider: main.into(),
        config,
        api_key,
    });

    let uses_main = table
        .get("ai_autocomplete_use_main_provider")
        .and_then(toml::Value::as_bool)
        .unwrap_or(true);
    let enabled = table
        .get("ai_autocomplete_enabled")
        .and_then(toml::Value::as_bool)
        .unwrap_or(false);
    if enabled
        && !uses_main
        && let Some(slug) =
            string(table, "ai_autocomplete_provider").map(|p| convert::ai_provider_slug(&p))
    {
        ai.autocomplete_provider = Some(slug.into());
        if slug != main {
            ai.providers.push(ImportedAiProvider {
                provider: slug.into(),
                config: provider_config(table, "ai_autocomplete"),
                api_key: string(table, "ai_autocomplete_api_key"),
            });
        }
    }
    ai
}

fn read_history(source: &CryoDbSource, limit: usize, snapshot: &mut CryoDbSnapshot) {
    if limit == 0 {
        return;
    }
    let path = source.file(legacy::HISTORY_FILE);
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => {
            snapshot
                .issues
                .push(format!("could not read {}: {error}", path.display()));
            return;
        }
    };
    let mut tail: VecDeque<ImportedHistory> = VecDeque::with_capacity(limit.min(1024));
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) => {
                snapshot
                    .issues
                    .push(format!("stopped reading {}: {error}", path.display()));
                break;
            }
        }
        let Ok(record) = serde_json::from_slice::<LegacyHistoryRecord>(line.trim_ascii()) else {
            continue;
        };
        let Ok(started) = chrono::DateTime::parse_from_rfc3339(&record.timestamp) else {
            continue;
        };
        if record.sql.trim().is_empty() {
            continue;
        }
        if tail.len() == limit {
            tail.pop_front();
            snapshot.history_beyond_cap += 1;
        }
        tail.push_back(ImportedHistory {
            connection_label: record.connection,
            started_at: started.timestamp(),
            statement: truncate_chars(record.sql, MAX_STATEMENT_CHARS),
            status: convert::history_status(&record.status),
        });
    }
    snapshot.history = tail.into();
}
