use futures::StreamExt;
use futures::channel::mpsc::UnboundedSender;

use crate::cancel::CancelToken;
use crate::config::{AiConfig, WireFormat};
use crate::error::{AiError, retry_backoff};
use crate::event::AgentEvent;
use crate::providers::{ProviderEvent, parser_for};
use crate::transport::{HttpRequest, Transport};
use crate::turn::TurnBuilder;

#[derive(Clone)]
pub(crate) struct EventSink {
    sender: UnboundedSender<AgentEvent>,
}

impl EventSink {
    pub(crate) fn new(sender: UnboundedSender<AgentEvent>) -> Self {
        Self { sender }
    }

    pub(crate) fn emit(&self, event: AgentEvent) {
        let _ = self.sender.unbounded_send(event);
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }
}

pub(crate) struct StepContext<'a> {
    pub(crate) transport: &'a dyn Transport,
    pub(crate) config: &'a AiConfig,
    pub(crate) wire: WireFormat,
    pub(crate) cancel: &'a CancelToken,
    pub(crate) sink: &'a EventSink,
}

pub(crate) enum StepFailure {
    Cancelled(Box<TurnBuilder>),
    Failed(AiError, Box<TurnBuilder>),
}

pub(crate) async fn run_step(
    context: &StepContext<'_>,
    request: &HttpRequest,
) -> Result<TurnBuilder, StepFailure> {
    let mut attempt = 0u32;
    loop {
        match attempt_once(context, request).await {
            Ok(turn) => {
                if let Some(usage) = turn.usage_event() {
                    context.sink.emit(usage);
                }
                return Ok(turn);
            }
            Err(StepFailure::Failed(error, turn))
                if !turn.produced_output()
                    && error.is_retryable()
                    && attempt < context.config.max_retries =>
            {
                let delay = error
                    .retry_after()
                    .unwrap_or_else(|| retry_backoff(attempt));
                attempt += 1;
                context.sink.emit(AgentEvent::Retrying {
                    attempt,
                    delay_ms: delay.as_millis() as u64,
                    reason: error.to_string(),
                });
                if context
                    .cancel
                    .run(tokio::time::sleep(delay))
                    .await
                    .is_none()
                {
                    return Err(StepFailure::Cancelled(turn));
                }
            }
            Err(failure) => return Err(failure),
        }
    }
}

async fn attempt_once(
    context: &StepContext<'_>,
    request: &HttpRequest,
) -> Result<TurnBuilder, StepFailure> {
    let idle = context.config.idle_timeout();
    let mut turn = TurnBuilder::default();
    let opened = context
        .cancel
        .run(tokio::time::timeout(idle, context.transport.send(request)))
        .await;
    let mut stream = match opened {
        None => return Err(StepFailure::Cancelled(Box::new(turn))),
        Some(Err(_)) => return Err(StepFailure::Failed(AiError::Timeout, Box::new(turn))),
        Some(Ok(Err(error))) => return Err(StepFailure::Failed(error, Box::new(turn))),
        Some(Ok(Ok(stream))) => stream,
    };
    let mut parser = parser_for(context.wire);
    loop {
        if context.sink.is_closed() {
            return Err(StepFailure::Cancelled(Box::new(turn)));
        }
        let next = context
            .cancel
            .run(tokio::time::timeout(idle, stream.next()))
            .await;
        let events = match next {
            None => return Err(StepFailure::Cancelled(Box::new(turn))),
            Some(Err(_)) => return Err(StepFailure::Failed(AiError::Timeout, Box::new(turn))),
            Some(Ok(Some(Err(error)))) => return Err(StepFailure::Failed(error, Box::new(turn))),
            Some(Ok(Some(Ok(bytes)))) => match parser.push(&bytes) {
                Ok(events) => events,
                Err(error) => return Err(StepFailure::Failed(error, Box::new(turn))),
            },
            Some(Ok(None)) => {
                let events = parser.finish();
                if let Err(error) = forward(&mut turn, events, context.sink) {
                    return Err(StepFailure::Failed(error, Box::new(turn)));
                }
                break;
            }
        };
        if let Err(error) = forward(&mut turn, events, context.sink) {
            return Err(StepFailure::Failed(error, Box::new(turn)));
        }
    }
    if !turn.finished() {
        return Err(StepFailure::Failed(AiError::EmptyResponse, Box::new(turn)));
    }
    Ok(turn)
}

fn forward(
    turn: &mut TurnBuilder,
    events: Vec<ProviderEvent>,
    sink: &EventSink,
) -> Result<(), AiError> {
    for event in events {
        if let ProviderEvent::Error(error) = event {
            return Err(error);
        }
        if let Some(public) = turn.apply(event) {
            sink.emit(public);
        }
    }
    Ok(())
}
