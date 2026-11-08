use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt;
use futures::future::BoxFuture;
use serde_json::{Value, json};

use super::*;
use crate::config::{Provider, WireFormat};
use crate::error::AiError;
use crate::event::StopReason;
use crate::message::{ContentBlock, Role};
use crate::tool::{ToolInvocation, ToolResult};
use crate::transport::{ScriptedReply, ScriptedTransport};

#[derive(Default)]
struct MockExecutor {
    calls: Mutex<Vec<ToolInvocation>>,
    approve_everything: bool,
    delay: Option<Duration>,
}

impl MockExecutor {
    fn calls(&self) -> Vec<ToolInvocation> {
        self.calls.lock().unwrap().clone()
    }
}

impl ToolExecutor for MockExecutor {
    fn execute(&self, call: ToolInvocation) -> BoxFuture<'_, ToolResult> {
        Box::pin(async move {
            if let Some(delay) = self.delay {
                tokio::time::sleep(delay).await;
            }
            let result = match call.name.as_str() {
                "list_tables" => ToolResult::table(
                    vec![String::from("name")],
                    vec![
                        vec![Some(String::from("users"))],
                        vec![Some(String::from("orders"))],
                    ],
                    None,
                ),
                "run_query" => ToolResult::json(json!({"rows": [[42]]})),
                _ => ToolResult::text("ok"),
            };
            self.calls.lock().unwrap().push(call);
            result
        })
    }

    fn requires_approval(&self, _call: &ToolInvocation) -> bool {
        self.approve_everything
    }
}

fn tools() -> Vec<ToolSpec> {
    vec![
        ToolSpec::new("list_tables", "List tables", json!({"type": "object", "properties": {"schema": {"type": "string"}}})),
        ToolSpec::new(
            "run_query",
            "Run a read-only query",
            json!({"type": "object", "properties": {"sql": {"type": "string"}}, "required": ["sql"]}),
        ),
        ToolSpec::new(
            "write_query",
            "Run a write",
            json!({"type": "object", "properties": {"sql": {"type": "string"}}, "required": ["sql"]}),
        )
        .with_approval(),
    ]
}

fn config() -> AgentConfig {
    let mut ai = AiConfig::new(Provider::Anthropic, "claude-test").with_api_key("key");
    ai.prompt_caching = false;
    AgentConfig::from(ai)
}

fn sse(events: &[Value]) -> String {
    events
        .iter()
        .map(|event| {
            format!(
                "event: {}\ndata: {event}\n\n",
                event["type"].as_str().unwrap()
            )
        })
        .collect()
}

fn anthropic_text(text: &str) -> ScriptedReply {
    ScriptedReply::chunked(
        &sse(&[
            json!({"type": "message_start", "message": {"usage": {"input_tokens": 20, "output_tokens": 1}}}),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}}),
            json!({"type": "content_block_stop", "index": 0}),
            json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 7}}),
            json!({"type": "message_stop"}),
        ]),
        11,
    )
}

fn anthropic_tool(id: &str, name: &str, arguments: Value) -> ScriptedReply {
    let raw = arguments.to_string();
    let (head, tail) = raw.split_at(raw.len() / 2);
    ScriptedReply::chunked(
        &sse(&[
            json!({"type": "message_start", "message": {"usage": {"input_tokens": 10, "output_tokens": 1}}}),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Checking."}}),
            json!({"type": "content_block_stop", "index": 0}),
            json!({"type": "content_block_start", "index": 1, "content_block": {"type": "tool_use", "id": id, "name": name, "input": {}}}),
            json!({"type": "content_block_delta", "index": 1, "delta": {"type": "input_json_delta", "partial_json": head}}),
            json!({"type": "content_block_delta", "index": 1, "delta": {"type": "input_json_delta", "partial_json": tail}}),
            json!({"type": "content_block_stop", "index": 1}),
            json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"}, "usage": {"output_tokens": 5}}),
            json!({"type": "message_stop"}),
        ]),
        7,
    )
}

struct Harness {
    transport: Arc<ScriptedTransport>,
    executor: Arc<MockExecutor>,
}

impl Harness {
    fn new(replies: Vec<ScriptedReply>, executor: MockExecutor) -> Self {
        Self {
            transport: Arc::new(ScriptedTransport::new(replies)),
            executor: Arc::new(executor),
        }
    }

    fn start(&self, config: AgentConfig) -> AgentRun {
        run_agent_with(
            self.transport.clone(),
            config,
            "You are Cryo AI.",
            vec![ChatMessage::user("How many users are there?")],
            tools(),
            self.executor.clone(),
        )
    }

    fn requests(&self) -> Vec<crate::transport::HttpRequest> {
        self.transport.requests()
    }
}

async fn drain(run: AgentRun, mut react: impl FnMut(&AgentEvent, &AgentHandle)) -> Vec<AgentEvent> {
    let AgentRun { handle, mut events } = run;
    let mut seen = Vec::new();
    while let Some(event) = events.next().await {
        react(&event, &handle);
        seen.push(event);
    }
    seen
}

fn done(events: &[AgentEvent]) -> StopReason {
    match events.last() {
        Some(AgentEvent::Done { stop_reason }) => stop_reason.clone(),
        other => panic!("last event was {other:?}"),
    }
}

fn committed(events: &[AgentEvent]) -> Vec<ChatMessage> {
    events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::MessageCommitted(message) => Some(message.clone()),
            _ => None,
        })
        .collect()
}

fn text(events: &[AgentEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::TextDelta(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn finished(events: &[AgentEvent]) -> Vec<(String, ToolResult)> {
    events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::ToolCallFinished { name, result, .. } => {
                Some((name.clone(), result.clone()))
            }
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn tool_call_then_result_then_final_answer() {
    let harness = Harness::new(
        vec![
            anthropic_tool(
                "toolu_1",
                "run_query",
                json!({"sql": "SELECT count(*) FROM users"}),
            ),
            anthropic_text("There are 42 users."),
        ],
        MockExecutor::default(),
    );
    let events = drain(harness.start(config()), |_, _| {}).await;

    assert_eq!(done(&events), StopReason::EndTurn);
    assert_eq!(text(&events), "Checking.There are 42 users.");
    assert!(events.contains(&AgentEvent::StepStarted { step: 1 }));
    assert!(events.contains(&AgentEvent::StepStarted { step: 2 }));
    assert!(events.contains(&AgentEvent::ToolCallStarted {
        id: String::from("toolu_1"),
        name: String::from("run_query")
    }));
    assert!(events.contains(&AgentEvent::ToolCallReady {
        id: String::from("toolu_1"),
        name: String::from("run_query"),
        arguments: json!({"sql": "SELECT count(*) FROM users"}),
    }));
    let deltas = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::ToolCallArgumentsDelta { json, .. } => Some(json.as_str()),
            _ => None,
        })
        .collect::<String>();
    assert_eq!(
        deltas,
        json!({"sql": "SELECT count(*) FROM users"}).to_string()
    );
    assert!(events.contains(&AgentEvent::Usage {
        input: 10,
        output: 5
    }));
    assert!(events.contains(&AgentEvent::Usage {
        input: 20,
        output: 7
    }));

    let calls = harness.executor.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].arguments,
        json!({"sql": "SELECT count(*) FROM users"})
    );

    let messages = committed(&events);
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[0].role, Role::Assistant);
    assert!(messages[0].has_tool_uses());
    assert_eq!(
        messages[1].content,
        vec![ContentBlock::tool_result(
            "toolu_1",
            "{\"rows\":[[42]]}",
            false
        )]
    );
    assert_eq!(messages[2].text(), "There are 42 users.");

    let requests = harness.requests();
    assert_eq!(requests.len(), 2);
    let second = &requests[1].body["messages"];
    assert_eq!(second.as_array().unwrap().len(), 3);
    assert_eq!(second[1]["content"][1]["type"], "tool_use");
    assert_eq!(
        second[2]["content"][0],
        json!({"type": "tool_result", "tool_use_id": "toolu_1", "content": "{\"rows\":[[42]]}"})
    );
    assert_eq!(requests[0].body["tools"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn approval_is_requested_and_approved_calls_run() {
    let harness = Harness::new(
        vec![
            anthropic_tool(
                "toolu_w",
                "write_query",
                json!({"sql": "DELETE FROM sessions WHERE expired"}),
            ),
            anthropic_text("Deleted."),
        ],
        MockExecutor::default(),
    );
    let events = drain(harness.start(config()), |event, handle| {
        if let AgentEvent::ApprovalRequired { id, .. } = event {
            assert!(handle.approve(id.clone()));
        }
    })
    .await;
    assert_eq!(done(&events), StopReason::EndTurn);
    assert!(events.contains(&AgentEvent::ApprovalRequired {
        id: String::from("toolu_w"),
        name: String::from("write_query"),
        arguments: json!({"sql": "DELETE FROM sessions WHERE expired"}),
    }));
    assert_eq!(harness.executor.calls().len(), 1);
}

#[tokio::test]
async fn denied_calls_are_reported_to_the_model_and_never_run() {
    let harness = Harness::new(
        vec![
            anthropic_tool("toolu_w", "write_query", json!({"sql": "DROP TABLE users"})),
            anthropic_text("Understood, I will not drop it."),
        ],
        MockExecutor::default(),
    );
    let events = drain(harness.start(config()), |event, handle| {
        if let AgentEvent::ApprovalRequired { id, .. } = event {
            handle.deny(id.clone(), Some(String::from("too risky")));
        }
    })
    .await;
    assert_eq!(done(&events), StopReason::EndTurn);
    assert!(harness.executor.calls().is_empty());
    let results = finished(&events);
    assert_eq!(results.len(), 1);
    assert!(results[0].1.is_error);
    let second = &harness.requests()[1].body["messages"][2]["content"][0];
    assert_eq!(second["is_error"], json!(true));
    let content = second["content"].as_str().unwrap();
    assert!(content.contains("denied"));
    assert!(content.contains("too risky"));
}

#[tokio::test]
async fn approvals_can_edit_arguments_and_executor_hooks_gate_calls() {
    let executor = MockExecutor {
        approve_everything: true,
        ..MockExecutor::default()
    };
    let harness = Harness::new(
        vec![
            anthropic_tool(
                "toolu_q",
                "run_query",
                json!({"sql": "SELECT * FROM users"}),
            ),
            anthropic_text("Done."),
        ],
        executor,
    );
    let events = drain(harness.start(config()), |event, handle| {
        if let AgentEvent::ApprovalRequired { id, .. } = event {
            handle.decide(
                id.clone(),
                ApprovalDecision::ApproveWithArguments(
                    json!({"sql": "SELECT * FROM users LIMIT 10"}),
                ),
            );
        }
    })
    .await;
    assert_eq!(done(&events), StopReason::EndTurn);
    assert_eq!(
        harness.executor.calls()[0].arguments,
        json!({"sql": "SELECT * FROM users LIMIT 10"})
    );
}

#[tokio::test(start_paused = true)]
async fn cancellation_during_streaming_stops_the_run() {
    let harness = Harness::new(vec![ScriptedReply::Hang], MockExecutor::default());
    let events = drain(harness.start(config()), |event, handle| {
        if let AgentEvent::StepStarted { .. } = event {
            handle.cancel();
        }
    })
    .await;
    assert_eq!(done(&events), StopReason::Cancelled);
    assert!(committed(&events).is_empty());
    assert_eq!(harness.requests().len(), 1);
}

#[tokio::test]
async fn cancellation_while_awaiting_approval_closes_the_tool_call() {
    let harness = Harness::new(
        vec![anthropic_tool(
            "toolu_w",
            "write_query",
            json!({"sql": "DELETE FROM t WHERE id = 1"}),
        )],
        MockExecutor::default(),
    );
    let events = drain(harness.start(config()), |event, handle| {
        if let AgentEvent::ApprovalRequired { .. } = event {
            handle.cancel();
        }
    })
    .await;
    assert_eq!(done(&events), StopReason::Cancelled);
    assert!(harness.executor.calls().is_empty());
    let messages = committed(&events);
    assert_eq!(messages.len(), 2);
    assert!(messages[1].is_tool_results());
    assert_eq!(harness.requests().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn cancellation_during_tool_execution_records_a_cancelled_result() {
    let executor = MockExecutor {
        delay: Some(Duration::from_secs(60)),
        ..MockExecutor::default()
    };
    let harness = Harness::new(
        vec![anthropic_tool("toolu_1", "list_tables", json!({}))],
        executor,
    );
    let run = harness.start(config());
    let handle = run.handle.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        handle.cancel();
    });
    let events = drain(run, |_, _| {}).await;
    assert_eq!(done(&events), StopReason::Cancelled);
    let results = finished(&events);
    assert_eq!(results.len(), 1);
    assert!(results[0].1.is_error);
}

#[tokio::test]
async fn max_steps_guard_stops_endless_tool_loops() {
    let harness = Harness::new(
        vec![
            anthropic_tool("t1", "list_tables", json!({})),
            anthropic_tool("t2", "list_tables", json!({})),
            anthropic_tool("t3", "list_tables", json!({})),
        ],
        MockExecutor::default(),
    );
    let events = drain(
        harness.start(AgentConfig {
            max_steps: 2,
            ..config()
        }),
        |_, _| {},
    )
    .await;
    assert_eq!(done(&events), StopReason::MaxSteps);
    assert!(events.contains(&AgentEvent::Error(AiError::MaxSteps(2))));
    assert_eq!(harness.requests().len(), 2);
    assert_eq!(harness.executor.calls().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn transient_failures_are_retried_with_backoff() {
    let harness = Harness::new(
        vec![
            ScriptedReply::Fail(AiError::Http {
                status: 529,
                message: String::from("Overloaded"),
                retry_after_ms: None,
            }),
            ScriptedReply::StreamThenError(
                Vec::new(),
                AiError::Provider {
                    code: String::from("overloaded_error"),
                    message: String::from("Overloaded"),
                },
            ),
            anthropic_text("Hello."),
        ],
        MockExecutor::default(),
    );
    let events = drain(harness.start(config()), |_, _| {}).await;
    assert_eq!(done(&events), StopReason::EndTurn);
    let retries = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Retrying {
                attempt, delay_ms, ..
            } => Some((*attempt, *delay_ms)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(retries, vec![(1, 400), (2, 800)]);
    assert_eq!(harness.requests().len(), 3);
}

#[tokio::test]
async fn permanent_failures_end_the_run_with_an_error() {
    let harness = Harness::new(
        vec![ScriptedReply::Fail(AiError::Http {
            status: 401,
            message: String::from("invalid x-api-key"),
            retry_after_ms: None,
        })],
        MockExecutor::default(),
    );
    let events = drain(harness.start(config()), |_, _| {}).await;
    assert_eq!(done(&events), StopReason::Error);
    assert!(
        events
            .iter()
            .any(|event| matches!(event, AgentEvent::Error(error) if error.is_auth()))
    );
    assert_eq!(harness.requests().len(), 1);
}

#[tokio::test]
async fn failures_after_output_keep_the_partial_answer_and_do_not_retry() {
    let partial = sse(&[
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Half an"}}),
    ]);
    let harness = Harness::new(
        vec![ScriptedReply::StreamThenError(
            vec![partial.into_bytes()],
            AiError::Network(String::from("connection reset")),
        )],
        MockExecutor::default(),
    );
    let events = drain(harness.start(config()), |_, _| {}).await;
    assert_eq!(done(&events), StopReason::Error);
    assert_eq!(committed(&events)[0].text(), "Half an");
    assert_eq!(harness.requests().len(), 1);
}

#[tokio::test]
async fn unknown_tools_and_bad_arguments_are_returned_as_errors() {
    let harness = Harness::new(
        vec![
            anthropic_tool("t1", "drop_database", json!({})),
            anthropic_tool("t2", "run_query", json!({"query": "SELECT 1"})),
            anthropic_text("Sorry."),
        ],
        MockExecutor::default(),
    );
    let events = drain(harness.start(config()), |_, _| {}).await;
    assert_eq!(done(&events), StopReason::EndTurn);
    assert!(harness.executor.calls().is_empty());
    let results = finished(&events);
    assert!(results.iter().all(|(_, result)| result.is_error));
    let rendered = results
        .iter()
        .map(|(_, result)| result.render_for_model(1_000))
        .collect::<Vec<_>>();
    assert!(rendered[0].contains("Unknown tool `drop_database`"));
    assert!(rendered[1].contains("Missing required argument(s): sql"));
}

#[tokio::test]
async fn invalid_configuration_fails_without_a_request() {
    let harness = Harness::new(Vec::new(), MockExecutor::default());
    let mut config = config();
    config.ai.api_key.clear();
    let events = drain(harness.start(config), |_, _| {}).await;
    assert_eq!(done(&events), StopReason::Error);
    assert!(matches!(
        events[0],
        AgentEvent::Error(AiError::NotConfigured(_))
    ));
    assert!(harness.requests().is_empty());
}

#[tokio::test(start_paused = true)]
async fn slow_tools_time_out() {
    let executor = MockExecutor {
        delay: Some(Duration::from_secs(600)),
        ..MockExecutor::default()
    };
    let harness = Harness::new(
        vec![
            anthropic_tool("t1", "list_tables", json!({})),
            anthropic_text("It timed out."),
        ],
        executor,
    );
    let events = drain(
        harness.start(AgentConfig {
            tool_timeout_secs: 5,
            ..config()
        }),
        |_, _| {},
    )
    .await;
    assert_eq!(done(&events), StopReason::EndTurn);
    let results = finished(&events);
    assert!(results[0].1.is_error);
    assert!(
        results[0]
            .1
            .render_for_model(200)
            .contains("timed out after 5 seconds")
    );
}

#[tokio::test]
async fn openai_compatible_loop_sends_tool_messages() {
    let first = concat!(
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"list_tables\",\"arguments\":\"{\\\"sch\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"ema\\\":\\\"public\\\"}\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n",
    );
    let second = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"<think>two rows</think>users and orders\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":9,\"completion_tokens\":3}}\n\n",
        "data: [DONE]\n\n",
    );
    let harness = Harness::new(
        vec![
            ScriptedReply::chunked(first, 5),
            ScriptedReply::chunked(second, 3),
        ],
        MockExecutor::default(),
    );
    let mut ai = AiConfig::new(Provider::Vllm, "qwen3-coder");
    ai.wire = Some(WireFormat::OpenAiChat);
    let events = drain(harness.start(AgentConfig::from(ai)), |_, _| {}).await;
    assert_eq!(done(&events), StopReason::EndTurn);
    assert_eq!(text(&events), "users and orders");
    assert!(events.contains(&AgentEvent::ReasoningDelta(String::from("two rows"))));
    assert_eq!(
        harness.executor.calls()[0].arguments,
        json!({"schema": "public"})
    );
    let requests = harness.requests();
    assert_eq!(requests[0].url, "http://localhost:8000/v1/chat/completions");
    let messages = requests[1].body["messages"].as_array().unwrap().clone();
    assert_eq!(messages[0]["role"], "system");
    assert_eq!(messages[2]["tool_calls"][0]["id"], "call_1");
    assert_eq!(messages[3]["role"], "tool");
    assert_eq!(messages[3]["tool_call_id"], "call_1");
    assert_eq!(messages[3]["content"], "name\nusers\norders\n(2 rows)");
}

#[tokio::test]
async fn the_driver_can_run_on_its_own_task() {
    let harness = Harness::new(vec![anthropic_text("Hi there.")], MockExecutor::default());
    let run = harness.start(config());
    let (driver, mut receiver) = run.events.into_parts();
    let task = tokio::spawn(driver);
    let mut collected = Vec::new();
    while let Some(event) = receiver.next().await {
        collected.push(event);
    }
    task.await.unwrap();
    assert_eq!(done(&collected), StopReason::EndTurn);
    assert_eq!(text(&collected), "Hi there.");
}

#[tokio::test]
async fn plain_completions_collect_text() {
    let transport = Arc::new(ScriptedTransport::new([anthropic_text("SELECT 1")]));
    let mut ai = AiConfig::new(Provider::Anthropic, "m").with_api_key("k");
    ai.prompt_caching = false;
    let text = crate::complete::complete_text_with(
        transport.clone(),
        &ai,
        "sys",
        vec![ChatMessage::user("one")],
    )
    .await;
    assert_eq!(text, Ok(String::from("SELECT 1")));
    assert!(transport.requests()[0].body.get("tools").is_none());

    let failing = Arc::new(ScriptedTransport::new([ScriptedReply::Fail(
        AiError::Http {
            status: 400,
            message: String::from("bad"),
            retry_after_ms: None,
        },
    )]));
    assert!(
        crate::complete::complete_text_with(failing, &ai, "sys", vec![ChatMessage::user("one")])
            .await
            .is_err()
    );
}

#[tokio::test]
async fn titles_and_sql_fixes_use_the_same_pipeline() {
    let mut ai = AiConfig::new(Provider::Anthropic, "m").with_api_key("k");
    ai.prompt_caching = false;
    let transport = Arc::new(ScriptedTransport::new([
        anthropic_text("\"Users by signup month\""),
        anthropic_text(
            "{\"explanation\":\"typo\",\"confidence\":0.9,\"fix_type\":\"syntax\",\"fixed_query\":\"SELECT 1\",\"diff_summary\":[\"SELEC -> SELECT\"]}",
        ),
    ]));
    let title =
        crate::title::generate_title_with(transport.clone(), &ai, "Show users by signup month")
            .await;
    assert_eq!(title, Ok(String::from("Users by signup month")));
    let request = crate::sql_fix::SqlFixRequest {
        driver: String::from("postgres"),
        query: String::from("SELEC 1"),
        error: String::from("syntax error"),
        ..crate::sql_fix::SqlFixRequest::default()
    };
    let fix = crate::sql_fix::generate_sql_fix_with(transport.clone(), &ai, &request)
        .await
        .unwrap();
    assert_eq!(fix.fixed_query.as_deref(), Some("SELECT 1"));
    let requests = transport.requests();
    assert_eq!(requests[0].body["max_tokens"], json!(64));
    assert!(
        requests[1].body["system"][0]["text"]
            .as_str()
            .unwrap()
            .contains("SQL repair")
    );
}

#[tokio::test]
async fn history_budget_trims_old_turns_before_sending() {
    let harness = Harness::new(vec![anthropic_text("ok")], MockExecutor::default());
    let mut history = Vec::new();
    for index in 0..10 {
        history.push(ChatMessage::user(format!(
            "old question {index} {}",
            "x".repeat(400)
        )));
        history.push(ChatMessage::assistant(format!("old answer {index}")));
    }
    history.push(ChatMessage::user("latest"));
    let run = run_agent_with(
        harness.transport.clone(),
        AgentConfig {
            history_token_budget: Some(300),
            ..config()
        },
        "sys",
        history,
        Vec::new(),
        harness.executor.clone(),
    );
    let events = drain(run, |_, _| {}).await;
    assert_eq!(done(&events), StopReason::EndTurn);
    let sent = harness.requests()[0].body["messages"]
        .as_array()
        .unwrap()
        .len();
    assert!(sent < 21, "{sent}");
    assert_eq!(
        harness.requests()[0].body["messages"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["content"][0]["text"],
        "latest"
    );
}

#[tokio::test]
async fn tool_calls_written_as_text_still_run_and_keep_their_approval() {
    let harness = Harness::new(
        vec![
            anthropic_text("```json\n{\"name\": \"list_tables\", \"arguments\": {}}\n```"),
            anthropic_text(
                "<tool_call>{\"name\": \"write_query\", \"arguments\": {\"sql\": \"DELETE FROM users\"}}</tool_call>",
            ),
            anthropic_text("Done."),
        ],
        MockExecutor::default(),
    );
    let events = drain(harness.start(config()), |event, handle| {
        if let AgentEvent::ApprovalRequired { id, .. } = event {
            handle.deny(id.clone(), None);
        }
    })
    .await;
    assert_eq!(done(&events), StopReason::EndTurn);
    assert!(
        events
            .iter()
            .any(|event| matches!(event, AgentEvent::TextRetracted))
    );
    assert!(events.iter().any(
        |event| matches!(event, AgentEvent::ApprovalRequired { name, .. } if name == "write_query")
    ));
    let names = harness
        .executor
        .calls()
        .into_iter()
        .map(|call| call.name)
        .collect::<Vec<_>>();
    assert_eq!(names, vec![String::from("list_tables")]);
    let history = committed(&events);
    assert!(history[0].has_tool_uses());
    assert!(
        !history[0]
            .content
            .iter()
            .any(|block| matches!(block, ContentBlock::Text { .. }))
    );
}
