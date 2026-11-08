use std::{collections::HashMap, path::PathBuf, process::Stdio, time::Duration};

use serde_json::json;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
};

use super::{
    CliAgent,
    bridge::{Bridge, SERVER_NAME},
    detect::{clean_output, find_binary, path_env},
    parse::{CliEvent, LineParser},
};
use crate::{
    agent::driver::Driver,
    error::AiError,
    event::{AgentEvent, StopReason},
    message::{ChatMessage, ContentBlock, Role},
};

const STDERR_LIMIT: usize = 64 * 1024;

fn transcript(messages: &[ChatMessage]) -> String {
    let mut parts = Vec::new();
    for message in messages {
        let text = message.text();
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let speaker = match message.role {
            Role::User => "User",
            Role::Assistant => "Assistant",
        };
        parts.push(format!("{speaker}:\n{text}"));
    }
    match parts.len() {
        0 => String::new(),
        1 => parts.remove(0).trim_start_matches("User:\n").to_string(),
        _ => format!(
            "Conversation so far, oldest first. Reply to the last user message.\n\n{}",
            parts.join("\n\n")
        ),
    }
}

fn prompt(agent: CliAgent, system: &str, messages: &[ChatMessage], tools: bool) -> String {
    let conversation = transcript(messages);
    let tool_note = if tools {
        format!(
            "\n\nUse the `{SERVER_NAME}` MCP tools to inspect the schema and run queries. Do not use any other tools."
        )
    } else {
        String::from(
            "\n\nYou cannot run queries in this mode. Answer from the schema and context above, and put any SQL in fenced code blocks.",
        )
    };
    match agent {
        CliAgent::Claude => format!("{conversation}{tool_note}"),
        _ => format!("<instructions>\n{system}{tool_note}\n</instructions>\n\n{conversation}"),
    }
}

fn workdir() -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!(
        "cryo-cli-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default()
    ));
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&dir)?;
    Ok(dir)
}

fn private_file(path: &std::path::Path, contents: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(contents.as_bytes())
}

const TOKEN_ENV: &str = "CRYO_MCP_TOKEN";
const CODEX_FEATURES_OFF: &[&str] = &[
    "shell_tool",
    "unified_exec",
    "apps",
    "plugins",
    "browser_use",
    "browser_use_external",
    "computer_use",
    "in_app_browser",
    "image_generation",
    "memories",
    "hooks",
    "multi_agent",
    "view_image",
];

const OPENCODE_LOCKDOWN: &str = r#"{"permission":{"edit":"deny","bash":"deny","webfetch":"deny"},"permissions":[{"action":"*","resource":"*","effect":"deny"}]}"#;
const CURSOR_LOCKDOWN: &str =
    r#"{"permissions":{"allow":[],"deny":["Shell(*)","Write(**)","Read(**)"]}}"#;

fn lock_down(agent: CliAgent, dir: &std::path::Path) -> std::io::Result<()> {
    match agent {
        CliAgent::OpenCode => std::fs::write(dir.join("opencode.json"), OPENCODE_LOCKDOWN),
        CliAgent::Cursor => {
            let config = dir.join(".cursor");
            std::fs::create_dir_all(&config)?;
            std::fs::write(config.join("cli.json"), CURSOR_LOCKDOWN)
        }
        _ => Ok(()),
    }
}

fn arguments(
    agent: CliAgent,
    driver: &Driver,
    bridge: Option<&Bridge>,
    dir: &std::path::Path,
) -> std::io::Result<Vec<String>> {
    let config = &driver.config.ai;
    let model = config.model.trim();
    let mut args: Vec<String> = Vec::new();
    let push = |args: &mut Vec<String>, items: &[&str]| {
        args.extend(items.iter().map(|item| item.to_string()));
    };
    match agent {
        CliAgent::Claude => {
            push(
                &mut args,
                &[
                    "-p",
                    "--output-format",
                    "stream-json",
                    "--verbose",
                    "--include-partial-messages",
                    "--tools",
                    "",
                    "--strict-mcp-config",
                    "--setting-sources",
                    "project",
                    "--no-session-persistence",
                    "--permission-mode",
                    "dontAsk",
                    "--system-prompt-file",
                ],
            );
            let system = dir.join("system-prompt.md");
            private_file(&system, &driver.system)?;
            args.push(system.display().to_string());
            if let Some(bridge) = bridge {
                let config =
                    json!({"mcpServers": {SERVER_NAME: {"type": "http", "url": bridge.url()}}});
                let path = dir.join("mcp.json");
                private_file(&path, &config.to_string())?;
                args.push(String::from("--mcp-config"));
                args.push(path.display().to_string());
                args.push(String::from("--allowed-tools"));
                args.push(format!("mcp__{SERVER_NAME}"));
            }
            if !model.is_empty() {
                push(&mut args, &["--model", model]);
            }
        }
        CliAgent::Codex => {
            push(
                &mut args,
                &[
                    "exec",
                    "--json",
                    "-s",
                    "read-only",
                    "--skip-git-repo-check",
                    "--ephemeral",
                    "--ignore-user-config",
                    "--ignore-rules",
                    "-c",
                    "approval_policy=\"never\"",
                    "-c",
                    "web_search=\"disabled\"",
                ],
            );
            for feature in CODEX_FEATURES_OFF {
                args.push(String::from("-c"));
                args.push(format!("features.{feature}=false"));
            }
            args.push(String::from("-C"));
            args.push(dir.display().to_string());
            if let Some(bridge) = bridge {
                args.push(String::from("-c"));
                args.push(format!(
                    "mcp_servers.{SERVER_NAME}.url=\"{}\"",
                    bridge.base()
                ));
                args.push(String::from("-c"));
                args.push(format!(
                    "mcp_servers.{SERVER_NAME}.bearer_token_env_var=\"{TOKEN_ENV}\""
                ));
                args.push(String::from("-c"));
                args.push(format!(
                    "mcp_servers.{SERVER_NAME}.default_tools_approval_mode=\"approve\""
                ));
            }
            if !model.is_empty() {
                push(&mut args, &["-m", model]);
            }
        }
        CliAgent::OpenCode => {
            push(&mut args, &["run", "--format", "json"]);
            if !model.is_empty() {
                push(&mut args, &["-m", model]);
            }
        }
        CliAgent::Cursor => {
            push(
                &mut args,
                &[
                    "-p",
                    "--output-format",
                    "stream-json",
                    "--stream-partial-output",
                    "--sandbox",
                    "enabled",
                ],
            );
            if !model.is_empty() {
                push(&mut args, &["--model", model]);
            }
        }
        CliAgent::Copilot => {
            push(
                &mut args,
                &["--output-format", "json", "-s", "--stream", "on"],
            );
            if !model.is_empty() {
                push(&mut args, &["--model", model]);
            }
        }
        CliAgent::Qwen => {
            push(
                &mut args,
                &[
                    "-o",
                    "stream-json",
                    "--include-partial-messages",
                    "--approval-mode",
                    "plan",
                ],
            );
            if !model.is_empty() {
                push(&mut args, &["-m", model]);
            }
        }
    }
    args.extend(agent.effort_args(config.reasoning));
    if agent == CliAgent::Codex {
        args.push(String::from("-"));
    }
    Ok(args)
}

fn classify(agent: CliAgent, message: &str) -> AiError {
    let lower = message.to_ascii_lowercase();
    if lower.contains("not logged in")
        || lower.contains("please log in")
        || lower.contains("login required")
        || lower.contains("authenticate")
        || lower.contains("unauthorized")
        || lower.contains("invalid api key")
    {
        return AiError::NotConfigured(format!(
            "{} is not signed in. Run `{}` in a terminal, then try again.",
            agent.label(),
            agent.login_hint()
        ));
    }
    if lower.contains("usage limit") || lower.contains("rate limit") || lower.contains("429") {
        return AiError::Http {
            status: 429,
            message: message.trim().to_string(),
            retry_after_ms: None,
        };
    }
    AiError::Provider {
        code: agent.slug().to_string(),
        message: message.trim().to_string(),
    }
}

fn terminate(child: &mut Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        let _ = std::process::Command::new("kill")
            .args(["-TERM", &format!("-{pid}")])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.start_kill();
}

pub(crate) async fn run_turn(driver: &mut Driver) -> StopReason {
    let agent = driver.config.ai.cli.agent;
    let command = driver.config.ai.cli.command.clone();
    let Some(binary) = find_binary(agent, &command) else {
        return driver.fail(AiError::NotConfigured(format!(
            "{} (`{}`) was not found. Install it or set its path in Settings > Cryo AI.",
            agent.label(),
            agent.binary()
        )));
    };
    let dir = match workdir() {
        Ok(dir) => dir,
        Err(error) => {
            return driver.fail(AiError::Provider {
                code: String::from("cli"),
                message: format!("Could not create a working folder: {error}"),
            });
        }
    };
    let stop = run_in(driver, agent, binary, &dir).await;
    let _ = std::fs::remove_dir_all(&dir);
    stop
}

async fn run_in(
    driver: &mut Driver,
    agent: CliAgent,
    binary: PathBuf,
    dir: &std::path::Path,
) -> StopReason {
    let mut bridge = if agent.supports_tools() && !driver.tools.is_empty() {
        match Bridge::start(driver.tools.clone()).await {
            Ok(bridge) => Some(bridge),
            Err(error) => {
                return driver.fail(AiError::Provider {
                    code: String::from("cli"),
                    message: format!("Could not start Cryo's tool bridge: {error}"),
                });
            }
        }
    } else {
        None
    };
    if let Err(error) = lock_down(agent, dir) {
        return driver.fail(AiError::Provider {
            code: agent.slug().to_string(),
            message: format!("Could not prepare the agent's workspace: {error}"),
        });
    }
    let input = prompt(agent, &driver.system, &driver.messages, bridge.is_some());
    let mut args = match arguments(agent, driver, bridge.as_ref(), dir) {
        Ok(args) => args,
        Err(error) => {
            return driver.fail(AiError::Provider {
                code: agent.slug().to_string(),
                message: format!("Could not prepare the agent's workspace: {error}"),
            });
        }
    };
    if agent != CliAgent::Codex && agent != CliAgent::Claude {
        if agent == CliAgent::Copilot {
            args.push(String::from("-p"));
        }
        args.push(input.clone());
    }
    let mut process = Command::new(&binary);
    process
        .args(&args)
        .current_dir(dir)
        .env("PATH", path_env())
        .env("NO_COLOR", "1")
        .env(
            TOKEN_ENV,
            bridge.as_ref().map(Bridge::token).unwrap_or_default(),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    process.process_group(0);
    let mut child = match process.spawn() {
        Ok(child) => child,
        Err(error) => {
            return driver.fail(AiError::Provider {
                code: agent.slug().to_string(),
                message: format!("Could not start {}: {error}", agent.label()),
            });
        }
    };
    driver.sink.emit(AgentEvent::StepStarted { step: 1 });
    if let Some(mut stdin) = child.stdin.take() {
        if matches!(agent, CliAgent::Claude | CliAgent::Codex) {
            let _ = stdin.write_all(input.as_bytes()).await;
        }
        drop(stdin);
    }
    let Some(stdout) = child.stdout.take() else {
        return driver.fail(AiError::EmptyResponse);
    };
    let stderr = child.stderr.take();
    let errors = tokio::spawn(async move {
        let mut buffer = Vec::new();
        if let Some(stderr) = stderr {
            let _ = stderr
                .take(STDERR_LIMIT as u64)
                .read_to_end(&mut buffer)
                .await;
        }
        clean_output(&String::from_utf8_lossy(&buffer))
    });

    let idle = Duration::from_secs(driver.config.ai.idle_timeout_secs.max(30));
    let mut lines = BufReader::new(stdout).lines();
    let mut parser = LineParser::new(agent);
    let mut text = String::new();
    let mut reasoning = String::new();
    let mut failure: Option<String> = None;
    let mut pending = HashMap::new();
    let mut cancelled = false;
    let mut timed_out = false;
    loop {
        let call = async {
            match bridge.as_mut() {
                Some(bridge) => bridge.calls.recv().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            _ = driver.cancel.cancelled() => {
                cancelled = true;
                break;
            }
            call = call => {
                let Some(call) = call else { continue };
                let id = call.invocation.id.clone();
                let name = call.invocation.name.clone();
                driver.sink.emit(AgentEvent::ToolCallStarted { id: id.clone(), name: name.clone() });
                driver.sink.emit(AgentEvent::ToolCallReady {
                    id,
                    name,
                    arguments: call.invocation.arguments.clone(),
                });
                let limit = driver.config.max_tool_output_chars;
                let (result, stopped) = driver.run_tool(call.invocation, &mut pending).await;
                let _ = call.reply.send((result.render_for_model(limit), result.is_error));
                if stopped {
                    cancelled = true;
                    break;
                }
            }
            line = tokio::time::timeout(idle, lines.next_line()) => {
                let line = match line {
                    Err(_) => {
                        timed_out = true;
                        break;
                    }
                    Ok(Ok(Some(line))) => line,
                    Ok(Ok(None)) | Ok(Err(_)) => break,
                };
                for event in parser.push(&line) {
                    match event {
                        CliEvent::Text(delta) => {
                            text.push_str(&delta);
                            driver.sink.emit(AgentEvent::TextDelta(delta));
                        }
                        CliEvent::Reasoning(delta) => {
                            reasoning.push_str(&delta);
                            driver.sink.emit(AgentEvent::ReasoningDelta(delta));
                        }
                        CliEvent::Usage { input, output } => {
                            driver.sink.emit(AgentEvent::Usage { input, output });
                        }
                        CliEvent::Failed(message) => failure = Some(message),
                        CliEvent::Finished => {}
                    }
                }
            }
        }
    }
    if cancelled || timed_out {
        terminate(&mut child);
    }
    let status = child.wait().await.ok();
    let stderr = errors.await.unwrap_or_default();
    drop(bridge);

    let mut content = Vec::new();
    if !reasoning.trim().is_empty() {
        content.push(ContentBlock::Reasoning {
            text: reasoning,
            signature: None,
        });
    }
    let has_text = !text.trim().is_empty();
    if has_text {
        content.push(ContentBlock::text(text.trim_end().to_string()));
    }
    driver.commit(ChatMessage::new(Role::Assistant, content));

    if cancelled {
        return StopReason::Cancelled;
    }
    if timed_out {
        return driver.fail(AiError::Timeout);
    }
    if let Some(message) = failure {
        return driver.fail(classify(agent, &message));
    }
    let succeeded = status.is_some_and(|status| status.success());
    if !succeeded && !has_text {
        let message = if stderr.is_empty() {
            format!("{} exited without a reply.", agent.label())
        } else {
            stderr
        };
        return driver.fail(classify(agent, &message));
    }
    if !has_text && !parser.wrote_text() {
        return driver.fail(AiError::EmptyResponse);
    }
    StopReason::EndTurn
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_with_their_own_tools_get_a_deny_all_workspace() {
        let dir = std::env::temp_dir().join(format!("cryo-lockdown-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        lock_down(CliAgent::OpenCode, &dir).unwrap();
        lock_down(CliAgent::Cursor, &dir).unwrap();
        let opencode: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("opencode.json")).unwrap())
                .unwrap();
        assert_eq!(opencode["permissions"][0]["effect"], "deny");
        let cursor: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(dir.join(".cursor").join("cli.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(cursor["permissions"]["deny"][0], "Shell(*)");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn single_questions_are_sent_as_is() {
        let messages = vec![ChatMessage::user("How many users?")];
        assert_eq!(transcript(&messages), "How many users?");
    }

    #[test]
    fn history_is_flattened_in_order() {
        let messages = vec![
            ChatMessage::user("List tables"),
            ChatMessage::assistant("users, orders"),
            ChatMessage::user("Count users"),
        ];
        let text = transcript(&messages);
        assert!(text.starts_with("Conversation so far"));
        let first = text.find("List tables").unwrap();
        let last = text.find("Count users").unwrap();
        assert!(first < last);
    }

    #[test]
    fn login_errors_point_to_the_login_command() {
        let error = classify(CliAgent::Claude, "Error: Not logged in · Please run /login");
        assert!(
            matches!(error, AiError::NotConfigured(message) if message.contains("claude auth login"))
        );
        let limited = classify(CliAgent::Codex, "You've hit your usage limit.");
        assert!(matches!(limited, AiError::Http { status: 429, .. }));
    }
}
