use std::collections::HashSet;

use ai::{
    DatabaseToolCall, ToolExecutor, ToolInvocation, ToolResult, database_tool_requires_approval,
};
use futures::{
    channel::{mpsc, oneshot},
    future::BoxFuture,
};
use ui::t;

pub(crate) struct ToolRequest {
    pub call: ToolInvocation,
    pub reply: oneshot::Sender<ToolResult>,
}

pub(crate) struct ChannelExecutor {
    sender: mpsc::UnboundedSender<ToolRequest>,
    approve_writes: bool,
    protected: HashSet<String>,
}

pub(crate) fn target_key(target: &str) -> String {
    target.trim().trim_start_matches('#').to_lowercase()
}

impl ChannelExecutor {
    pub(crate) fn new(
        approve_writes: bool,
        protected: HashSet<String>,
    ) -> (Self, mpsc::UnboundedReceiver<ToolRequest>) {
        let (sender, receiver) = mpsc::unbounded();
        (
            Self {
                sender,
                approve_writes,
                protected,
            },
            receiver,
        )
    }

    fn needs_approval(&self, name: &str, arguments: &serde_json::Value) -> bool {
        if !database_tool_requires_approval(name, arguments) {
            return false;
        }
        if self.approve_writes {
            return true;
        }
        match DatabaseToolCall::parse(name, arguments) {
            Ok(call) => call
                .connection()
                .is_some_and(|target| self.protected.contains(&target_key(target))),
            Err(_) => true,
        }
    }
}

impl ToolExecutor for ChannelExecutor {
    fn execute(&self, call: ToolInvocation) -> BoxFuture<'_, ToolResult> {
        let (reply, response) = oneshot::channel();
        let sent = self.sender.unbounded_send(ToolRequest { call, reply });
        Box::pin(async move {
            if sent.is_err() {
                return ToolResult::error(t("The assistant panel was closed."));
            }
            response
                .await
                .unwrap_or_else(|_| ToolResult::error(t("The tool was interrupted.")))
        })
    }

    fn requires_approval(&self, call: &ToolInvocation) -> bool {
        self.needs_approval(&call.name, &call.arguments)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn writes_to_a_production_connection_need_approval_from_any_thread() {
        let protected = HashSet::from([String::from("7"), String::from("prod db")]);
        let (executor, _requests) = ChannelExecutor::new(false, protected);
        assert!(executor.needs_approval(
            "write_query",
            &json!({"connection": "#7", "sql": "DROP TABLE t"})
        ));
        assert!(executor.needs_approval(
            "write_query",
            &json!({"connection": "Prod DB", "sql": "DELETE FROM t"})
        ));
        assert!(!executor.needs_approval(
            "write_query",
            &json!({"connection": "3", "sql": "DELETE FROM t"})
        ));
        assert!(
            !executor.needs_approval("run_query", &json!({"connection": "7", "sql": "SELECT 1"}))
        );
    }
}
