use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};

const RETRYABLE_STATUS: [u16; 9] = [408, 409, 425, 429, 500, 502, 503, 504, 529];
const RETRYABLE_PROVIDER_KINDS: [&str; 5] = [
    "overloaded_error",
    "rate_limit_error",
    "api_error",
    "server_error",
    "rate_limit_exceeded",
];
const MAX_RETRY_AFTER: Duration = Duration::from_secs(30);

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum AiError {
    NotConfigured(String),
    Http {
        status: u16,
        message: String,
        retry_after_ms: Option<u64>,
    },
    Network(String),
    Timeout,
    Provider {
        code: String,
        message: String,
    },
    Parse(String),
    EmptyResponse,
    Cancelled,
    MaxSteps(usize),
}

impl AiError {
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Http { status, .. } => RETRYABLE_STATUS.contains(status),
            Self::Network(message) => is_retryable_message(message),
            Self::Timeout => true,
            Self::Provider { code, message } => {
                RETRYABLE_PROVIDER_KINDS.contains(&code.as_str()) || is_retryable_message(message)
            }
            _ => false,
        }
    }

    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Http {
                retry_after_ms: Some(ms),
                ..
            } => Some(Duration::from_millis(*ms).min(MAX_RETRY_AFTER)),
            _ => None,
        }
    }

    pub fn is_auth(&self) -> bool {
        matches!(
            self,
            Self::Http {
                status: 401 | 403,
                ..
            }
        )
    }

    pub fn from_status(status: u16, body: &str, retry_after_ms: Option<u64>) -> Self {
        let message = parse_error_body(body).unwrap_or_else(|| {
            let trimmed = body.trim();
            truncate_chars(trimmed, 400)
        });
        Self::Http {
            status,
            message,
            retry_after_ms,
        }
    }
}

impl fmt::Display for AiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotConfigured(message) => f.write_str(message),
            Self::Http {
                status, message, ..
            } => {
                let hint = match status {
                    401 => " Check the API key.",
                    403 => " The key is not allowed to use this model.",
                    404 => " Check the base URL and model id.",
                    _ => "",
                };
                if message.is_empty() {
                    write!(f, "AI request failed ({status}).{hint}")
                } else {
                    write!(f, "AI request failed ({status}): {message}{hint}")
                }
            }
            Self::Network(message) => write!(f, "Could not reach the AI provider: {message}"),
            Self::Timeout => f.write_str("The AI provider stopped responding."),
            Self::Provider { code, message } if code.is_empty() => {
                write!(f, "The AI provider reported an error: {message}")
            }
            Self::Provider { code, message } => {
                write!(f, "The AI provider reported an error ({code}): {message}")
            }
            Self::Parse(message) => write!(f, "Unexpected AI response: {message}"),
            Self::EmptyResponse => f.write_str("The AI response was empty."),
            Self::Cancelled => f.write_str("Cancelled."),
            Self::MaxSteps(steps) => write!(
                f,
                "Stopped after {steps} steps without a final answer. Ask again to continue."
            ),
        }
    }
}

impl std::error::Error for AiError {}

pub fn parse_error_body(body: &str) -> Option<String> {
    let value = serde_json::from_str::<serde_json::Value>(body).ok()?;
    let candidates = [
        "/error/message",
        "/error",
        "/message",
        "/detail",
        "/error/metadata/raw",
    ];
    candidates.iter().find_map(|pointer| {
        value
            .pointer(pointer)
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    })
}

pub fn is_retryable_message(error: &str) -> bool {
    let text = error.to_ascii_lowercase();
    const NEEDLES: [&str; 11] = [
        "timeout",
        "timed out",
        "connection reset",
        "connection refused",
        "connection closed",
        "unexpected eof",
        "temporarily unavailable",
        "overloaded",
        "rate limit",
        "too many requests",
        "error sending request",
    ];
    NEEDLES.iter().any(|needle| text.contains(needle))
        || RETRYABLE_STATUS.iter().any(|code| {
            text.contains(&format!("({code})")) || text.contains(&format!("status {code}"))
        })
}

pub fn retry_backoff(attempt: u32) -> Duration {
    let shift = attempt.min(4);
    Duration::from_millis(400u64.saturating_mul(1u64 << shift))
}

pub(crate) fn truncate_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((index, _)) => format!("{}…", &text[..index]),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_bodies_from_each_provider_are_understood() {
        assert_eq!(
            parse_error_body(
                r#"{"type":"error","error":{"type":"invalid_request_error","message":"bad model"}}"#
            ),
            Some(String::from("bad model"))
        );
        assert_eq!(
            parse_error_body(r#"{"error":"model 'x' not found"}"#),
            Some(String::from("model 'x' not found"))
        );
        assert_eq!(
            parse_error_body(r#"{"detail":"Not Found"}"#),
            Some(String::from("Not Found"))
        );
        assert_eq!(parse_error_body("<html>502</html>"), None);
    }

    #[test]
    fn status_errors_fall_back_to_the_raw_body() {
        let error = AiError::from_status(502, "  upstream died  ", None);
        assert_eq!(error.to_string(), "AI request failed (502): upstream died");
        assert!(error.is_retryable());
    }

    #[test]
    fn retryable_classification_matches_transient_failures() {
        assert!(
            AiError::Http {
                status: 429,
                message: String::new(),
                retry_after_ms: None
            }
            .is_retryable()
        );
        assert!(
            AiError::Http {
                status: 529,
                message: String::new(),
                retry_after_ms: None
            }
            .is_retryable()
        );
        assert!(
            !AiError::Http {
                status: 401,
                message: String::new(),
                retry_after_ms: None
            }
            .is_retryable()
        );
        assert!(
            AiError::Provider {
                code: String::from("overloaded_error"),
                message: String::from("Overloaded")
            }
            .is_retryable()
        );
        assert!(
            !AiError::Provider {
                code: String::from("invalid_request_error"),
                message: String::from("bad")
            }
            .is_retryable()
        );
        assert!(AiError::Timeout.is_retryable());
        assert!(!AiError::Cancelled.is_retryable());
        assert!(is_retryable_message("AI request failed (500): internal"));
        assert!(is_retryable_message(
            "connection closed before message completed"
        ));
        assert!(!is_retryable_message("invalid api key"));
    }

    #[test]
    fn backoff_grows_exponentially_and_caps() {
        assert_eq!(retry_backoff(0), Duration::from_millis(400));
        assert_eq!(retry_backoff(1), Duration::from_millis(800));
        assert_eq!(retry_backoff(4), Duration::from_millis(6400));
        assert_eq!(retry_backoff(9), Duration::from_millis(6400));
    }

    #[test]
    fn retry_after_is_capped() {
        let error = AiError::Http {
            status: 429,
            message: String::new(),
            retry_after_ms: Some(120_000),
        };
        assert_eq!(error.retry_after(), Some(Duration::from_secs(30)));
    }

    #[test]
    fn errors_round_trip_through_json() {
        for error in [
            AiError::NotConfigured(String::from("no key")),
            AiError::Timeout,
            AiError::MaxSteps(3),
            AiError::Http {
                status: 429,
                message: String::from("slow down"),
                retry_after_ms: Some(10),
            },
        ] {
            let json = serde_json::to_string(&error).unwrap();
            assert_eq!(serde_json::from_str::<AiError>(&json).unwrap(), error);
        }
    }

    #[test]
    fn truncation_respects_char_boundaries() {
        assert_eq!(truncate_chars("héllo", 2), "hé…");
        assert_eq!(truncate_chars("hi", 5), "hi");
    }
}
