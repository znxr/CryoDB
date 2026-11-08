use std::rc::Rc;

use domain::ConnectionId;
use gpui::{App, Context, Global, Task, Window};

use crate::Workspace;

pub struct DiagramToolCall {
    pub name: String,
    pub arguments: serde_json::Value,
    pub connection: Option<ConnectionId>,
    pub schema: Option<String>,
}

pub type DiagramToolHandler = Rc<
    dyn Fn(
        &mut Workspace,
        DiagramToolCall,
        &mut Window,
        &mut Context<Workspace>,
    ) -> Task<Result<String, String>>,
>;

struct DiagramTools(DiagramToolHandler);

impl Global for DiagramTools {}

pub fn set_diagram_tools(handler: DiagramToolHandler, cx: &mut App) {
    cx.set_global(DiagramTools(handler));
}

pub fn diagram_tools(cx: &App) -> Option<DiagramToolHandler> {
    cx.try_global::<DiagramTools>()
        .map(|tools| tools.0.clone())
}
