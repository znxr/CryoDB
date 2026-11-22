use clap_complete::{CompletionCandidate, env::Shells};
use storage::Storage;

use crate::error::CliError;

pub const VAR: &str = "CRYO_COMPLETE";

pub fn connection_names() -> Vec<CompletionCandidate> {
    let Some(dir) = storage::config_dir() else {
        return Vec::new();
    };
    candidates(Storage::at(dir).load_connections().value.connections())
}

fn candidates(connections: &[storage::StoredConnection]) -> Vec<CompletionCandidate> {
    connections
        .iter()
        .filter(|connection| !connection.name.is_empty())
        .map(|connection| {
            CompletionCandidate::new(connection.name.clone())
                .help(Some(connection.driver.clone().into()))
        })
        .collect()
}

pub fn write_registration(shell: clap_complete::Shell) -> Result<(), CliError> {
    let name = shell.to_string();
    let shells = Shells::builtins();
    let completer = shells
        .completer(&name)
        .ok_or_else(|| CliError::usage(format!("No completion for {name}.")))?;
    let mut script = Vec::new();
    completer
        .write_registration(VAR, "cryo", "cryo", "cryo", &mut script)
        .map_err(|error| CliError::general(error.to_string()))?;
    std::io::Write::write_all(&mut std::io::stdout(), &script)
        .map_err(|error| CliError::general(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(name: &str, driver: &str) -> storage::StoredConnection {
        let mut connection: storage::StoredConnection =
            serde_json::from_value(serde_json::json!({ "driver": driver })).unwrap();
        connection.name = name.to_owned();
        connection
    }

    #[test]
    fn saved_connections_become_candidates_with_their_driver() {
        let found = candidates(&[
            stored("shop", "sqlite"),
            stored("", "postgres"),
            stored("Big data", "duckdb"),
        ]);
        let values: Vec<_> = found
            .iter()
            .map(|candidate| candidate.get_value().to_string_lossy().into_owned())
            .collect();
        assert_eq!(values, ["shop", "Big data"]);
        assert_eq!(
            found[0].get_help().map(ToString::to_string).as_deref(),
            Some("sqlite")
        );
    }

    #[test]
    fn every_listed_shell_has_a_registration() {
        for shell in [
            clap_complete::Shell::Bash,
            clap_complete::Shell::Zsh,
            clap_complete::Shell::Fish,
            clap_complete::Shell::Elvish,
            clap_complete::Shell::PowerShell,
        ] {
            let name = shell.to_string();
            let shells = Shells::builtins();
            let completer = shells.completer(&name).expect(&name);
            let mut script = Vec::new();
            completer
                .write_registration(VAR, "cryo", "cryo", "cryo", &mut script)
                .unwrap();
            let script = String::from_utf8(script).unwrap();
            assert!(script.contains(VAR), "{name}");
        }
    }
}
