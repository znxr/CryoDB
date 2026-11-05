use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::document::{Decoded, decode_items};

pub(crate) const CONVERSATIONS_DIR: &str = "conversations";
pub(crate) const CONVERSATION_INDEX_FILE: &str = "conversations/index.json";
pub(crate) const CONVERSATION_INDEX_VERSION: u32 = 1;
pub(crate) const CONVERSATION_VERSION: u32 = 1;
const MAX_ID_LEN: usize = 64;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConversationMeta {
    pub id: String,
    pub title: String,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connection_id: Option<u32>,
    pub pinned: bool,
    pub title_locked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

impl ConversationMeta {
    pub fn new(title: impl Into<String>, now: i64) -> Self {
        Self {
            id: new_conversation_id(),
            title: title.into(),
            created_at: now,
            updated_at: now,
            ..Self::default()
        }
    }
}

pub fn new_conversation_id() -> String {
    static SEQUENCE: AtomicU32 = AtomicU32::new(0);
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or_default();
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed) & 0xffff;
    format!(
        "{millis:x}-{sequence:04x}-{:x}",
        std::process::id() & 0xffff
    )
}

pub fn is_valid_conversation_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

pub(crate) fn conversation_file(id: &str) -> String {
    format!("{CONVERSATIONS_DIR}/{id}.json")
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ConversationIndex {
    conversations: Vec<ConversationMeta>,
}

#[derive(Deserialize)]
struct RawIndex {
    #[serde(default)]
    conversations: Vec<Value>,
}

impl ConversationIndex {
    pub(crate) fn decode(value: Value) -> Result<Decoded<Self>, String> {
        let raw: RawIndex = serde_json::from_value(value).map_err(|error| error.to_string())?;
        let (conversations, skipped) = decode_items::<ConversationMeta>(raw.conversations);
        let mut index = Self {
            conversations: conversations
                .into_iter()
                .filter(|meta| is_valid_conversation_id(&meta.id))
                .collect(),
        };
        index.sort();
        Ok(Decoded {
            value: index,
            skipped,
        })
    }

    fn sort(&mut self) {
        self.conversations
            .sort_by_key(|meta| std::cmp::Reverse(meta.updated_at));
    }

    pub fn conversations(&self) -> &[ConversationMeta] {
        &self.conversations
    }

    pub fn get(&self, id: &str) -> Option<&ConversationMeta> {
        self.conversations.iter().find(|meta| meta.id == id)
    }

    pub fn is_empty(&self) -> bool {
        self.conversations.is_empty()
    }

    pub fn len(&self) -> usize {
        self.conversations.len()
    }

    pub(crate) fn upsert(&mut self, meta: ConversationMeta) {
        match self
            .conversations
            .iter_mut()
            .find(|existing| existing.id == meta.id)
        {
            Some(existing) => *existing = meta,
            None => self.conversations.push(meta),
        }
        self.sort();
    }

    pub(crate) fn edit(&mut self, id: &str, edit: impl FnOnce(&mut ConversationMeta)) -> bool {
        let Some(meta) = self.conversations.iter_mut().find(|meta| meta.id == id) else {
            return false;
        };
        edit(meta);
        self.sort();
        true
    }

    pub(crate) fn remove(&mut self, id: &str) -> Option<ConversationMeta> {
        let index = self.conversations.iter().position(|meta| meta.id == id)?;
        Some(self.conversations.remove(index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_path_safe() {
        let first = new_conversation_id();
        let second = new_conversation_id();
        assert_ne!(first, second);
        assert!(is_valid_conversation_id(&first));
        assert!(!is_valid_conversation_id("../secrets"));
        assert!(!is_valid_conversation_id(""));
        assert!(!is_valid_conversation_id("a/b"));
        assert!(!is_valid_conversation_id(&"x".repeat(65)));
    }

    #[test]
    fn index_sorts_newest_first_and_skips_bad_entries() {
        let decoded = ConversationIndex::decode(serde_json::json!({
            "conversations": [
                {"id": "a", "title": "old", "updated_at": 1},
                {"id": "b", "title": "new", "updated_at": 9},
                {"id": "../x", "title": "bad id", "updated_at": 5},
                {"id": 3}
            ]
        }))
        .unwrap();
        assert_eq!(decoded.skipped, 1);
        let titles: Vec<&str> = decoded
            .value
            .conversations()
            .iter()
            .map(|meta| meta.title.as_str())
            .collect();
        assert_eq!(titles, ["new", "old"]);
    }
}
