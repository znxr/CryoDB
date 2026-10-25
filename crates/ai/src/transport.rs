use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use futures::future::BoxFuture;
use futures::stream::{self, BoxStream, StreamExt};
use serde_json::Value;

use crate::error::AiError;

pub type ByteStream = BoxStream<'static, Result<Vec<u8>, AiError>>;

const SECRET_HEADERS: [&str; 3] = ["authorization", "x-api-key", "api-key"];

#[derive(Clone, PartialEq)]
pub struct HttpRequest {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Value,
}

impl HttpRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

impl fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let headers = self
            .headers
            .iter()
            .map(|(name, value)| {
                let shown = if SECRET_HEADERS
                    .iter()
                    .any(|secret| name.eq_ignore_ascii_case(secret))
                {
                    "<redacted>"
                } else {
                    value.as_str()
                };
                (name.as_str(), shown)
            })
            .collect::<Vec<_>>();
        f.debug_struct("HttpRequest")
            .field("url", &self.url)
            .field("headers", &headers)
            .field("body", &self.body)
            .finish()
    }
}

pub trait Transport: Send + Sync {
    fn send<'a>(&'a self, request: &'a HttpRequest) -> BoxFuture<'a, Result<ByteStream, AiError>>;
}

pub struct ReqwestTransport {
    client: Result<reqwest::Client, String>,
}

impl ReqwestTransport {
    pub fn new(connect_timeout: Duration) -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(connect_timeout)
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(2)
            .tcp_keepalive(Duration::from_secs(30))
            .user_agent(concat!("Cryo/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|error| error_chain(&error));
        Self { client }
    }

    pub fn with_client(client: reqwest::Client) -> Self {
        Self { client: Ok(client) }
    }
}

impl Default for ReqwestTransport {
    fn default() -> Self {
        Self::new(Duration::from_secs(10))
    }
}

pub fn shared_transport() -> Arc<dyn Transport> {
    static SHARED: OnceLock<Arc<ReqwestTransport>> = OnceLock::new();
    SHARED
        .get_or_init(|| Arc::new(ReqwestTransport::default()))
        .clone()
}

impl Transport for ReqwestTransport {
    fn send<'a>(&'a self, request: &'a HttpRequest) -> BoxFuture<'a, Result<ByteStream, AiError>> {
        Box::pin(async move {
            let client = self
                .client
                .as_ref()
                .map_err(|error| AiError::Network(error.clone()))?;
            let body = serde_json::to_vec(&request.body)
                .map_err(|error| AiError::Parse(error.to_string()))?;
            let mut builder = client
                .post(&request.url)
                .header(reqwest::header::CONTENT_TYPE, "application/json");
            for (name, value) in &request.headers {
                builder = builder.header(name.as_str(), value.as_str());
            }
            let response = builder.body(body).send().await.map_err(map_error)?;
            let status = response.status();
            if !status.is_success() {
                let retry_after_ms = retry_after_ms(response.headers());
                let text = response.text().await.unwrap_or_default();
                return Err(AiError::from_status(status.as_u16(), &text, retry_after_ms));
            }
            let stream = response
                .bytes_stream()
                .map(|chunk| chunk.map(|bytes| bytes.to_vec()).map_err(map_error));
            Ok(stream.boxed())
        })
    }
}

fn retry_after_ms(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let read = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
    };
    if let Some(ms) = read("retry-after-ms").and_then(|value| value.parse::<f64>().ok()) {
        return Some(ms.max(0.0) as u64);
    }
    read("retry-after")
        .and_then(|value| value.parse::<f64>().ok())
        .map(|seconds| (seconds.max(0.0) * 1000.0) as u64)
}

fn map_error(error: reqwest::Error) -> AiError {
    if error.is_timeout() {
        AiError::Timeout
    } else {
        AiError::Network(error_chain(&error))
    }
}

fn error_chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if !text.contains(&cause_text) {
            text.push_str(": ");
            text.push_str(&cause_text);
        }
        source = cause.source();
    }
    text
}

#[derive(Clone, Debug)]
pub enum ScriptedReply {
    Stream(Vec<Vec<u8>>),
    StreamThenError(Vec<Vec<u8>>, AiError),
    Fail(AiError),
    Hang,
}

impl ScriptedReply {
    pub fn body(text: &str) -> Self {
        Self::chunked(text, 16)
    }

    pub fn chunked(text: &str, size: usize) -> Self {
        Self::Stream(
            text.as_bytes()
                .chunks(size.max(1))
                .map(<[u8]>::to_vec)
                .collect(),
        )
    }
}

#[derive(Default)]
pub struct ScriptedTransport {
    replies: Mutex<VecDeque<ScriptedReply>>,
    requests: Mutex<Vec<HttpRequest>>,
}

impl ScriptedTransport {
    pub fn new(replies: impl IntoIterator<Item = ScriptedReply>) -> Self {
        Self {
            replies: Mutex::new(replies.into_iter().collect()),
            requests: Mutex::new(Vec::new()),
        }
    }

    pub fn push(&self, reply: ScriptedReply) {
        if let Ok(mut replies) = self.replies.lock() {
            replies.push_back(reply);
        }
    }

    pub fn requests(&self) -> Vec<HttpRequest> {
        self.requests
            .lock()
            .map(|requests| requests.clone())
            .unwrap_or_default()
    }
}

impl Transport for ScriptedTransport {
    fn send<'a>(&'a self, request: &'a HttpRequest) -> BoxFuture<'a, Result<ByteStream, AiError>> {
        if let Ok(mut requests) = self.requests.lock() {
            requests.push(request.clone());
        }
        let reply = self
            .replies
            .lock()
            .ok()
            .and_then(|mut replies| replies.pop_front());
        Box::pin(async move {
            match reply {
                None => Err(AiError::Network(String::from("no scripted reply left"))),
                Some(ScriptedReply::Fail(error)) => Err(error),
                Some(ScriptedReply::Stream(chunks)) => {
                    Ok(stream::iter(chunks.into_iter().map(Ok)).boxed())
                }
                Some(ScriptedReply::StreamThenError(chunks, error)) => Ok(stream::iter(chunks)
                    .map(Ok)
                    .chain(stream::once(async move { Err(error) }))
                    .boxed()),
                Some(ScriptedReply::Hang) => Ok(stream::pending().boxed()),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn request_debug_redacts_credentials() {
        let request = HttpRequest {
            url: String::from("https://x"),
            headers: vec![
                (String::from("Authorization"), String::from("Bearer sk-1")),
                (String::from("x-api-key"), String::from("sk-2")),
                (String::from("accept"), String::from("text/event-stream")),
            ],
            body: json!({}),
        };
        let rendered = format!("{request:?}");
        assert!(!rendered.contains("sk-1"));
        assert!(!rendered.contains("sk-2"));
        assert!(rendered.contains("text/event-stream"));
        assert_eq!(request.header("authorization"), Some("Bearer sk-1"));
    }

    #[tokio::test]
    async fn scripted_transport_replays_in_order_and_records_requests() {
        let transport = ScriptedTransport::new([
            ScriptedReply::chunked("abcdef", 4),
            ScriptedReply::Fail(AiError::Timeout),
        ]);
        let request = HttpRequest {
            url: String::from("u"),
            headers: Vec::new(),
            body: json!({"n": 1}),
        };
        let chunks = transport
            .send(&request)
            .await
            .unwrap()
            .collect::<Vec<_>>()
            .await;
        assert_eq!(chunks, vec![Ok(b"abcd".to_vec()), Ok(b"ef".to_vec())]);
        assert!(matches!(
            transport.send(&request).await,
            Err(AiError::Timeout)
        ));
        assert!(transport.send(&request).await.is_err());
        assert_eq!(transport.requests().len(), 3);
    }
}
