use std::sync::Arc;

use crate::{ConnectionId, ResultSet};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct DocumentId(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum DocumentKind {
    Query,
    Table,
}

#[derive(Clone)]
pub struct QueryDocument {
    pub id: DocumentId,
    pub kind: DocumentKind,
    pub title: Arc<str>,
    pub connection: ConnectionId,
    pub text: Arc<str>,
    pub dirty: bool,
    pub result: Option<Arc<dyn ResultSet>>,
}
