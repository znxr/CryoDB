use std::{
    env,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use tokio::process::Command;

use super::CliAgent;

const PROBE_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CliProbe {
    pub agent: CliAgent,
    pub path: PathBuf,
    pub version: Option<String>,
    pub signed_in: Option<bool>,
}

fn home() -> Option<PathBuf> {
    env::var_os("HOME").map(PathBuf::from)
}

pub(crate) fn search_path() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = env::var_os("PATH")
        .map(|path| env::split_paths(&path).collect())
        .unwrap_or_default();
    if let Some(home) = home() {
        for extra in [
            ".local/bin",
            ".claude/local",
            ".npm-global/bin",
            ".bun/bin",
            ".volta/bin",
            ".opencode/bin",
            ".cargo/bin",
            ".local/share/mise/shims",
            ".asdf/shims",
        ] {
            dirs.push(home.join(extra));
        }
    }
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    dirs.dedup();
    dirs
}

fn executable(path: &Path) -> bool {
    path.is_file()
}

pub fn find_binary(agent: CliAgent, command: &str) -> Option<PathBuf> {
    let command = command.trim();
    let name = command
        .split_whitespace()
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(agent.binary());
    if name.contains('/') || name.contains('\\') {
        let path = PathBuf::from(name);
        return executable(&path).then_some(path);
    }
    search_path()
        .into_iter()
        .map(|dir| dir.join(name))
        .find(|path| executable(path))
}

pub(crate) fn path_env() -> std::ffi::OsString {
    env::join_paths(search_path()).unwrap_or_default()
}

pub(crate) fn version_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| {
            line.chars().any(|c| c.is_ascii_digit())
                && !line.to_ascii_lowercase().starts_with("run ")
        })
        .map(|line| line.trim_end_matches('.').to_string())
}

pub(crate) fn clean_output(text: &str) -> String {
    text.lines()
        .filter(|line| !line.trim_start().starts_with("mise "))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

async fn capture(path: &Path, args: &[&str]) -> Option<(bool, String)> {
    let mut command = Command::new(path);
    command
        .args(args)
        .env("PATH", path_env())
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let output = tokio::time::timeout(PROBE_TIMEOUT, command.output())
        .await
        .ok()?
        .ok()?;
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Some((output.status.success(), clean_output(&text)))
}

pub async fn probe_cli(agent: CliAgent, command: &str) -> Option<CliProbe> {
    let path = find_binary(agent, command)?;
    let version = capture(&path, &["--version"])
        .await
        .and_then(|(_, text)| version_line(&text));
    let signed_in = match agent {
        CliAgent::Codex => capture(&path, &["login", "status"])
            .await
            .map(|(ok, text)| ok && text.to_ascii_lowercase().contains("logged in")),
        CliAgent::Cursor => capture(&path, &["status"]).await.map(|(ok, text)| {
            let text = text.to_ascii_lowercase();
            ok && !text.contains("not logged") && !text.contains("not authenticated")
        }),
        _ => None,
    };
    Some(CliProbe {
        agent,
        path,
        version,
        signed_in,
    })
}

pub async fn detect_clis() -> Vec<CliProbe> {
    let probes = CliAgent::ALL.map(|agent| probe_cli(agent, ""));
    futures::future::join_all(probes)
        .await
        .into_iter()
        .flatten()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mise_banners_are_dropped() {
        assert_eq!(
            clean_output(
                "mise ~/.config/mise/config.toml tools: codex@0.166.0\ncodex-cli 0.166.0\n"
            ),
            "codex-cli 0.166.0"
        );
    }

    #[test]
    fn versions_skip_update_hints() {
        assert_eq!(
            version_line("GitHub Copilot CLI 1.0.106.\nRun 'copilot update' to check for updates."),
            Some(String::from("GitHub Copilot CLI 1.0.106"))
        );
        assert_eq!(
            version_line("2.1.318 (Claude Code)"),
            Some(String::from("2.1.318 (Claude Code)"))
        );
    }

    #[test]
    fn explicit_paths_must_exist() {
        assert_eq!(
            find_binary(CliAgent::Claude, "/nonexistent/claude -p"),
            None
        );
    }
}
