use std::{
    io::{BufRead, Write},
    process::{Command, Stdio},
};

use serde_json::{Value, json};

use crate::{error::CliError, guide::GUIDE};

const PROTOCOL: &str = "2025-06-18";
const KNOWN_PROTOCOLS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18"];
const MAX_OUTPUT: usize = 400_000;

fn tools() -> Value {
    let connection = json!({ "type": "string", "description": "Saved connection name or id (see list_connections)" });
    json!([
        {
            "name": "list_connections",
            "description": "List the database connections saved in Cryo. Never includes passwords.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "schema_context",
            "description": "Compact summary of a database schema (tables, columns, keys, foreign keys), sized for a context window. Call this before writing SQL.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "connection": connection,
                    "budget": { "type": "integer", "description": "Longest summary in characters", "default": 12000 },
                    "tables": { "type": "array", "items": { "type": "string" }, "description": "Tables to describe in full" }
                },
                "required": ["connection"]
            }
        },
        {
            "name": "describe_table",
            "description": "Columns, keys, indexes, foreign keys and the CREATE statement of one table.",
            "inputSchema": {
                "type": "object",
                "properties": { "connection": connection, "table": { "type": "string", "description": "table or schema.table" } },
                "required": ["connection", "table"]
            }
        },
        {
            "name": "run_query",
            "description": "Run SQL (or the database's own query language) on a saved connection and return the rows as JSON. Several statements run in order. Results stop at max_rows.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "connection": connection,
                    "sql": { "type": "string" },
                    "database": { "type": "string", "description": "Another database on the same server" },
                    "max_rows": { "type": "integer", "default": 1000 },
                    "read_only": { "type": "boolean", "description": "Open the connection read-only so the database refuses writes", "default": false },
                    "timeout_seconds": { "type": "integer" }
                },
                "required": ["connection", "sql"]
            }
        },
        {
            "name": "explain_query",
            "description": "Query plan for a statement, without running it.",
            "inputSchema": {
                "type": "object",
                "properties": { "connection": connection, "sql": { "type": "string" } },
                "required": ["connection", "sql"]
            }
        },
        {
            "name": "search_history",
            "description": "Statements the user ran before in Cryo, newest first.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "connection": connection,
                    "text": { "type": "string", "description": "Only statements containing this" },
                    "limit": { "type": "integer", "default": 20 }
                }
            }
        }
    ])
}

fn text<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn required<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    text(args, key).ok_or_else(|| format!("\"{key}\" is required."))
}

fn invocation(name: &str, args: &Value) -> Result<(Vec<String>, Option<String>), String> {
    let mut argv: Vec<String> = vec![String::from("--json")];
    let mut stdin = None;
    let connection = |argv: &mut Vec<String>| -> Result<(), String> {
        argv.push(format!("--connection={}", required(args, "connection")?));
        Ok(())
    };
    match name {
        "list_connections" => argv.push(String::from("connections")),
        "schema_context" => {
            argv.push(String::from("context"));
            connection(&mut argv)?;
            if let Some(budget) = args.get("budget").and_then(Value::as_u64) {
                argv.extend([String::from("--budget"), budget.to_string()]);
            }
            for table in args
                .get("tables")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(table) = table.as_str() {
                    argv.push(format!("--table={table}"));
                }
            }
        }
        "describe_table" => {
            argv.push(String::from("describe"));
            connection(&mut argv)?;
            argv.push(String::from("--"));
            argv.push(required(args, "table")?.to_string());
        }
        "run_query" => {
            argv.push(String::from("query"));
            connection(&mut argv)?;
            if let Some(database) = text(args, "database") {
                argv.push(format!("--database={database}"));
            }
            if let Some(rows) = args.get("max_rows").and_then(Value::as_u64) {
                argv.extend([String::from("--max-rows"), rows.to_string()]);
            }
            if args.get("read_only").and_then(Value::as_bool) == Some(true) {
                argv.push(String::from("--read-only"));
            }
            if let Some(seconds) = args
                .get("timeout_seconds")
                .and_then(Value::as_u64)
                .filter(|secs| *secs > 0)
            {
                argv.extend([String::from("--timeout"), seconds.to_string()]);
            }
            stdin = Some(required(args, "sql")?.to_string());
        }
        "explain_query" => {
            argv.push(String::from("explain"));
            connection(&mut argv)?;
            argv.push(String::from("--"));
            argv.push(required(args, "sql")?.to_string());
        }
        "search_history" => {
            argv.push(String::from("history"));
            if text(args, "connection").is_some() {
                connection(&mut argv)?;
            }
            if let Some(search) = text(args, "text") {
                argv.push(format!("--search={search}"));
            }
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(20)
                .clamp(1, 200);
            argv.extend([String::from("--limit"), limit.to_string()]);
        }
        other => return Err(format!("Unknown tool {other}.")),
    }
    Ok((argv, stdin))
}

fn call(name: &str, args: &Value) -> (String, bool) {
    let (argv, input) = match invocation(name, args) {
        Ok(parts) => parts,
        Err(error) => return (error, true),
    };
    let Ok(exe) = std::env::current_exe() else {
        return (String::from("Could not find the cryo command."), true);
    };
    let mut command = Command::new(exe);
    command
        .args(&argv)
        .env_remove("CRYO_CONNECTION")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return (format!("Could not run cryo: {error}"), true),
    };
    if let (Some(sql), Some(mut stdin)) = (input, child.stdin.take()) {
        let _ = stdin.write_all(sql.as_bytes());
    }
    let output = match child.wait_with_output() {
        Ok(output) => output,
        Err(error) => return (format!("cryo did not finish: {error}"), true),
    };
    let mut body = String::from_utf8_lossy(&output.stdout).into_owned();
    if body.trim().is_empty() {
        body = String::from_utf8_lossy(&output.stderr).into_owned();
    }
    if body.len() > MAX_OUTPUT {
        let mut cut = MAX_OUTPUT;
        while !body.is_char_boundary(cut) {
            cut -= 1;
        }
        body.truncate(cut);
        body.push_str("\n… output cut; ask for fewer rows or columns.");
    }
    (body, !output.status.success())
}

fn reply(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn failure(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

pub fn handle(message: &Value) -> Option<Value> {
    let id = message.get("id")?.clone();
    let method = message
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    Some(match method {
        "initialize" => {
            let asked = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(PROTOCOL);
            let version = if KNOWN_PROTOCOLS.contains(&asked) {
                asked
            } else {
                PROTOCOL
            };
            reply(
                &id,
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "cryo", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": GUIDE,
                }),
            )
        }
        "ping" => reply(&id, json!({})),
        "tools/list" => reply(&id, json!({ "tools": tools() })),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(failure(&id, -32602, "tools/call needs a tool name."));
            };
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let (text, is_error) = call(name, &args);
            reply(
                &id,
                json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }),
            )
        }
        _ => failure(&id, -32601, &format!("Method {method} is not supported.")),
    })
}

pub fn serve() -> Result<(), CliError> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line.map_err(|error| CliError::general(error.to_string()))?;
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(batch)) => {
                let replies: Vec<Value> = batch.iter().filter_map(handle).collect();
                (!replies.is_empty()).then_some(Value::Array(replies))
            }
            Ok(message) => handle(&message),
            Err(_) => Some(failure(
                &Value::Null,
                -32700,
                "Could not parse the message.",
            )),
        };
        if let Some(response) = response {
            let text = serde_json::to_string(&response)
                .map_err(|error| CliError::general(error.to_string()))?;
            writeln!(stdout, "{text}").map_err(|error| CliError::general(error.to_string()))?;
            stdout
                .flush()
                .map_err(|error| CliError::general(error.to_string()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_answers_with_a_known_protocol() {
        let reply = handle(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}})).unwrap();
        assert_eq!(reply["result"]["protocolVersion"], "2024-11-05");
        let reply = handle(&json!({"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"1999-01-01"}})).unwrap();
        assert_eq!(reply["result"]["protocolVersion"], PROTOCOL);
    }

    #[test]
    fn notifications_get_no_reply() {
        assert!(handle(&json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
    }

    #[test]
    fn tool_arguments_never_become_flags() {
        let (argv, stdin) = invocation(
            "describe_table",
            &json!({"connection":"shop","table":"--help"}),
        )
        .unwrap();
        assert_eq!(argv.last().map(String::as_str), Some("--help"));
        assert_eq!(argv[argv.len() - 2], "--");
        assert!(stdin.is_none());
        let (argv, stdin) =
            invocation("run_query", &json!({"connection":"shop","sql":"select 1"})).unwrap();
        assert!(!argv.iter().any(|arg| arg.contains("select")));
        assert_eq!(stdin.as_deref(), Some("select 1"));
    }

    #[test]
    fn values_that_look_like_flags_stay_values() {
        let (argv, _) = invocation(
            "run_query",
            &json!({"connection":"--url=evil","sql":"x","database":"-d"}),
        )
        .unwrap();
        assert!(argv.contains(&String::from("--connection=--url=evil")));
        assert!(argv.contains(&String::from("--database=-d")));
    }

    #[test]
    fn missing_arguments_are_reported() {
        assert!(invocation("run_query", &json!({"connection":"shop"})).is_err());
    }
}
