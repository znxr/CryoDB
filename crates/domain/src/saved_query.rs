use std::sync::Arc;

use crate::ConnectionId;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SavedQuery {
    pub id: u32,
    pub folder: Arc<str>,
    pub name: Arc<str>,
    pub description: Arc<str>,
    pub statement: Arc<str>,
    pub connection: Option<ConnectionId>,
    pub tags: Vec<Arc<str>>,
    pub shared: bool,
    pub starred: bool,
    pub owner: Arc<str>,
    pub updated: Arc<str>,
    pub updated_at: i64,
}
