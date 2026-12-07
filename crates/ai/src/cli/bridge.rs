use std::{
    collections::hash_map::RandomState,
    hash::{BuildHasher, Hasher},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot},
    task::JoinHandle,
};

use crate::tool::{ToolInvocation, ToolSpec};

pub(crate) const SERVER_NAME: &str = "cryo";
const MAX_BODY: usize = 4 * 1024 * 1024;

pub(crate) struct BridgeCall {
    pub invocation: ToolInvocation,
    pub reply: oneshot::Sender<(String, bool)>,
}

pub(crate) struct Bridge {
    url: String,
    base: String,
    token: String,
    pub calls: mpsc::UnboundedReceiver<BridgeCall>,
    task: JoinHandle<()>,
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn token() -> String {
    let state = RandomState::new();
    let mut parts = String::new();
    for salt in 0..2u64 {
        let mut hasher = state.build_hasher();
        hasher.write_u64(salt);
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or_default(),
        );
        hasher.write_u32(std::process::id());
        parts.push_str(&format!("{:016x}", hasher.finish()));
    }
    parts
}

struct Shared {
    path: String,
    base_path: String,
    token: String,
    tools: Vec<ToolSpec>,
    calls: mpsc::UnboundedSender<BridgeCall>,
    next_id: AtomicU64,
}

impl Bridge {
    pub(crate) async fn start(tools: Vec<ToolSpec>) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        let secret = token();
        let path = format!("/mcp/{secret}");
        let (sender, calls) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            path: path.clone(),
            base_path: String::from("/mcp"),
            token: secret.clone(),
            tools,
            calls: sender,
            next_id: AtomicU64::new(1),
        });
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let shared = shared.clone();
                tokio::spawn(async move {
                    let _ = serve(stream, shared).await;
                });
            }
        });
        Ok(Self {
            url: format!("http://127.0.0.1:{port}{path}"),
            base: format!("http://127.0.0.1:{port}/mcp"),
            token: secret,
            calls,
            task,
        })
    }

    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    pub(crate) fn base(&self) -> &str {
        &self.base
    }

    pub(crate) fn token(&self) -> &str {
        &self.token
    }
}

struct Request {
    method: String,
    path: String,
    bearer: Option<String>,
    body: Vec<u8>,
}

fn same(left: &str, right: &str) -> bool {
    left.len() == right.len()
        && left
            .bytes()
            .zip(right.bytes())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0
}

fn authorized(shared: &Shared, request: &Request) -> bool {
    let route = request.path.split('?').next().unwrap_or_default();
    if same(route, &shared.path) {
        return true;
    }
    route == shared.base_path
        && request
            .bearer
            .as_deref()
            .is_some_and(|bearer| same(bearer, &shared.token))
}

async fn read_request(reader: &mut BufReader<TcpStream>) -> std::io::Result<Option<Request>> {
    let mut line = String::new();
    if reader.read_line(&mut line).await? == 0 {
        return Ok(None);
    }
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or_default().to_string();
    let mut length = 0usize;
    let mut bearer = None;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).await? == 0 {
            return Ok(None);
        }
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            let name = name.trim();
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            } else if name.eq_ignore_ascii_case("authorization") {
                bearer = value
                    .trim()
                    .strip_prefix("Bearer ")
                    .map(|token| token.trim().to_string());
            }
        }
    }
    if length > MAX_BODY {
        return Ok(None);
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await?;
    Ok(Some(Request {
        method,
        path,
        bearer,
        body,
    }))
}

async fn respond(
    stream: &mut BufReader<TcpStream>,
    status: &str,
    extra: &str,
    body: &str,
) -> std::io::Result<()> {
    let content_type = if body.is_empty() {
        ""
    } else {
        "Content-Type: application/json\r\n"
    };
    let head = format!(
        "HTTP/1.1 {status}\r\n{content_type}{extra}Content-Length: {}\r\nConnection: keep-alive\r\n\r\n",
        body.len()
    );
    let stream = stream.get_mut();
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body.as_bytes()).await?;
    stream.flush().await
}

async fn serve(stream: TcpStream, shared: Arc<Shared>) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream);
    while let Some(request) = read_request(&mut reader).await? {
        if !authorized(&shared, &request) {
            respond(&mut reader, "404 Not Found", "", "").await?;
            continue;
        }
        match request.method.as_str() {
            "POST" => {
                let Ok(message) = serde_json::from_slice::<Value>(&request.body) else {
                    let error = rpc_error(Value::Null, -32700, "Parse error");
                    respond(&mut reader, "400 Bad Request", "", &error.to_string()).await?;
                    continue;
                };
                let initialize =
                    message.get("method").and_then(Value::as_str) == Some("initialize");
                match handle(&shared, message).await {
                    Some(reply) => {
                        let extra = if initialize {
                            "Mcp-Session-Id: cryo\r\n"
                        } else {
                            ""
                        };
                        respond(&mut reader, "200 OK", extra, &reply.to_string()).await?
                    }
                    None => respond(&mut reader, "202 Accepted", "", "").await?,
                }
            }
            "DELETE" => respond(&mut reader, "200 OK", "", "").await?,
            _ => respond(&mut reader, "405 Method Not Allowed", "Allow: POST\r\n", "").await?,
        }
    }
    Ok(())
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn rpc_result(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

async fn handle(shared: &Shared, message: Value) -> Option<Value> {
    let id = message.get("id").cloned()?;
    let method = message
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    Some(match method {
        "initialize" => {
            let version = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2025-06-18");
            rpc_result(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION")},
                    "instructions": "Database tools from Cryo. Every call runs against the user's active connection and may need the user's approval in Cryo."
                }),
            )
        }
        "ping" => rpc_result(id, json!({})),
        "tools/list" => {
            let tools: Vec<Value> = shared
                .tools
                .iter()
                .map(|tool| {
                    json!({
                        "name": tool.name,
                        "description": tool.description,
                        "inputSchema": tool.parameters,
                    })
                })
                .collect();
            rpc_result(id, json!({"tools": tools}))
        }
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let (text, is_error) = call(shared, name, arguments).await;
            rpc_result(
                id,
                json!({"content": [{"type": "text", "text": text}], "isError": is_error}),
            )
        }
        _ => rpc_error(id, -32601, "Method not found"),
    })
}

async fn call(shared: &Shared, name: String, arguments: Value) -> (String, bool) {
    let number = shared.next_id.fetch_add(1, Ordering::Relaxed);
    let (reply, answer) = oneshot::channel();
    let invocation = ToolInvocation {
        id: format!("cli-{number}"),
        name,
        arguments,
    };
    if shared.calls.send(BridgeCall { invocation, reply }).is_err() {
        return (
            String::from("Cryo is no longer running this conversation."),
            true,
        );
    }
    answer
        .await
        .unwrap_or_else(|_| (String::from("The tool call was cancelled."), true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    async fn post(url: &str, body: &str) -> String {
        post_as(url, "", body).await
    }

    async fn post_as(url: &str, extra: &str, body: &str) -> String {
        let address = url.trim_start_matches("http://");
        let (host, path) = address.split_once('/').unwrap();
        let mut stream = TcpStream::connect(host).await.unwrap();
        let request = format!(
            "POST /{path} HTTP/1.1\r\nHost: {host}\r\n{extra}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut reader = BufReader::new(stream);
        let mut status = String::new();
        reader.read_line(&mut status).await.unwrap();
        let mut length = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            if line.trim().is_empty() {
                break;
            }
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).await.unwrap();
        format!("{} {}", status.trim(), String::from_utf8(body).unwrap())
    }

    #[tokio::test]
    async fn lists_and_calls_tools_over_http() {
        let spec = ToolSpec::new("run_query", "Run SQL", json!({"type": "object"}));
        let mut bridge = Bridge::start(vec![spec]).await.unwrap();
        let url = bridge.url().to_string();
        let listed = post(&url, r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).await;
        assert!(listed.starts_with("HTTP/1.1 200"));
        assert!(listed.contains("\"run_query\""));
        let caller = tokio::spawn({
            let url = url.clone();
            async move {
                post(
                    &url,
                    r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"run_query","arguments":{"sql":"select 1"}}}"#,
                )
                .await
            }
        });
        let call = bridge.calls.recv().await.unwrap();
        assert_eq!(call.invocation.name, "run_query");
        assert_eq!(call.invocation.arguments["sql"], "select 1");
        call.reply.send((String::from("1 row"), false)).unwrap();
        let answered = caller.await.unwrap();
        assert!(answered.contains("1 row"));
        let wrong = url.replace("/mcp/", "/mcp/x");
        assert!(post(&wrong, "{}").await.starts_with("HTTP/1.1 404"));
        let list = r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#;
        assert!(post(bridge.base(), list).await.starts_with("HTTP/1.1 404"));
        let forged = post_as(bridge.base(), "Authorization: Bearer nope\r\n", list).await;
        assert!(forged.starts_with("HTTP/1.1 404"));
        let header = format!("Authorization: Bearer {}\r\n", bridge.token());
        assert!(
            post_as(bridge.base(), &header, list)
                .await
                .starts_with("HTTP/1.1 200")
        );
    }
}
