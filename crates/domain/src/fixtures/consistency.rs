use std::collections::HashSet;

use crate::{ConnectionId, MessagePart, ToolCall, ToolOutput, ToolStatus, fixtures};

fn catalog_ids() -> HashSet<ConnectionId> {
    fixtures::connections()
        .iter()
        .map(|connection| connection.id)
        .collect()
}

fn tool_calls() -> Vec<ToolCall> {
    fixtures::conversations()
        .into_iter()
        .flat_map(|conversation| conversation.messages)
        .flat_map(|message| message.parts)
        .filter_map(|part| match part {
            MessagePart::ToolCall(call) => Some(call),
            _ => None,
        })
        .collect()
}

#[test]
fn fixtures_only_reference_catalog_connections() {
    let known = catalog_ids();
    let history = fixtures::history();
    let saved = fixtures::saved_queries();
    let conversations = fixtures::conversations();
    let referenced = history
        .iter()
        .map(|entry| Some(entry.connection))
        .chain(saved.iter().map(|query| query.connection))
        .chain(
            conversations
                .iter()
                .map(|conversation| conversation.connection),
        );
    for connection in referenced.flatten() {
        assert!(known.contains(&connection), "{connection:?}");
    }
}

#[test]
fn fixture_ids_are_unique() {
    let history = fixtures::history();
    let history_ids: HashSet<u32> = history.iter().map(|entry| entry.id).collect();
    assert_eq!(history_ids.len(), history.len());

    let saved = fixtures::saved_queries();
    let saved_ids: HashSet<u32> = saved.iter().map(|query| query.id).collect();
    assert_eq!(saved_ids.len(), saved.len());

    let conversations = fixtures::conversations();
    let conversation_ids: HashSet<u32> = conversations.iter().map(|item| item.id).collect();
    assert_eq!(conversation_ids.len(), conversations.len());

    let message_ids: Vec<u32> = conversations
        .iter()
        .flat_map(|conversation| conversation.messages.iter().map(|message| message.id))
        .collect();
    assert_eq!(
        message_ids.iter().collect::<HashSet<_>>().len(),
        message_ids.len()
    );

    let calls = tool_calls();
    let call_ids: HashSet<u32> = calls.iter().map(|call| call.id).collect();
    assert_eq!(call_ids.len(), calls.len());
}

#[test]
fn conversations_only_use_catalogued_tools() {
    let tools: HashSet<&str> = fixtures::assistant_tools()
        .iter()
        .map(|tool| tool.name)
        .collect();
    for call in tool_calls() {
        assert!(tools.contains(&*call.tool), "{}", call.tool);
    }
}

#[test]
fn agentic_run_ends_waiting_for_index_approval() {
    let conversations = fixtures::conversations();
    let run = &conversations[0];
    let Some(MessagePart::ToolCall(pending)) = run.messages.last().and_then(|message| {
        message
            .parts
            .iter()
            .rfind(|part| matches!(part, MessagePart::ToolCall(_)))
    }) else {
        panic!("last assistant message has no tool call");
    };
    assert_eq!(&*pending.tool, "create_index");
    assert_eq!(pending.status, ToolStatus::AwaitingApproval);
    assert!(matches!(pending.output, Some(ToolOutput::Sql(_))));

    let query_rows = tool_calls().into_iter().find_map(|call| match call.output {
        Some(ToolOutput::Table { columns, rows }) if &*call.tool == "run_query" => {
            Some((columns.len(), rows))
        }
        _ => None,
    });
    let (width, rows) = query_rows.expect("run_query table output");
    assert!(rows.iter().all(|row| row.len() == width));
}

#[test]
fn console_lines_are_chronological() {
    let lines = fixtures::console_lines();
    assert!(lines.windows(2).all(|pair| pair[0].time <= pair[1].time));
}
