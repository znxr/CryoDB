use ai::{ToolExecutor, ToolInvocation, ToolResult, database_tool_requires_approval};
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
}

impl ChannelExecutor {
    pub(crate) fn new(approve_writes: bool) -> (Self, mpsc::UnboundedReceiver<ToolRequest>) {
        let (sender, receiver) = mpsc::unbounded();
        (
            Self {
                sender,
                approve_writes,
            },
            receiver,
        )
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
        self.approve_writes && database_tool_requires_approval(&call.name, &call.arguments)
    }
}
