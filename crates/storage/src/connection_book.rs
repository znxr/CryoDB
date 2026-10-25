use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::connection::StoredConnection;
use crate::document::{Decoded, decode_items};

pub(crate) const CONNECTIONS_FILE: &str = "connections.json";
pub(crate) const CONNECTIONS_VERSION: u32 = 1;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionBook {
    #[serde(default)]
    next_id: u32,
    #[serde(default)]
    connections: Vec<StoredConnection>,
}

#[derive(Deserialize)]
struct RawBook {
    #[serde(default)]
    next_id: u32,
    #[serde(default)]
    connections: Vec<Value>,
}

impl ConnectionBook {
    pub fn from_connections(connections: Vec<StoredConnection>) -> Self {
        let mut book = Self {
            next_id: 0,
            connections,
        };
        book.normalize();
        book
    }

    pub(crate) fn decode(value: Value) -> Result<Decoded<Self>, String> {
        let raw: RawBook = serde_json::from_value(value).map_err(|error| error.to_string())?;
        let (connections, skipped) = decode_items(raw.connections);
        let mut book = Self {
            next_id: raw.next_id,
            connections,
        };
        book.normalize();
        Ok(Decoded {
            value: book,
            skipped,
        })
    }

    fn normalize(&mut self) {
        let max = self.connections.iter().map(|c| c.id).max().unwrap_or(0);
        self.next_id = self.next_id.max(max.saturating_add(1)).max(1);
        let mut seen = HashSet::new();
        for index in 0..self.connections.len() {
            let id = self.connections[index].id;
            if id == 0 || !seen.insert(id) {
                let fresh = self.allocate_id();
                self.connections[index].id = fresh;
                seen.insert(fresh);
            }
        }
    }

    fn allocate_id(&mut self) -> u32 {
        let id = self.next_id.max(1);
        self.next_id = id.saturating_add(1);
        id
    }

    pub fn connections(&self) -> &[StoredConnection] {
        &self.connections
    }

    pub fn len(&self) -> usize {
        self.connections.len()
    }

    pub fn is_empty(&self) -> bool {
        self.connections.is_empty()
    }

    pub fn get(&self, id: u32) -> Option<&StoredConnection> {
        self.connections.iter().find(|c| c.id == id)
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut StoredConnection> {
        self.connections.iter_mut().find(|c| c.id == id)
    }

    pub fn find_by_identity(&self, identity: &str) -> Option<&StoredConnection> {
        self.connections.iter().find(|c| c.identity() == identity)
    }

    pub fn insert(&mut self, mut connection: StoredConnection) -> u32 {
        connection.id = self.allocate_id();
        let id = connection.id;
        self.connections.push(connection);
        id
    }

    pub fn upsert(&mut self, connection: StoredConnection) -> u32 {
        let id = connection.id;
        match self.get_mut(id).filter(|_| id != 0) {
            Some(existing) => {
                *existing = connection;
                id
            }
            None => self.insert(connection),
        }
    }

    pub fn remove(&mut self, id: u32) -> Option<StoredConnection> {
        let index = self.connections.iter().position(|c| c.id == id)?;
        Some(self.connections.remove(index))
    }

    pub fn duplicate(&mut self, id: u32) -> Option<u32> {
        let mut copy = self.get(id)?.clone();
        copy.name = format!("{} copy", copy.name.trim());
        copy.favorite = false;
        copy.last_used = None;
        Some(self.insert(copy))
    }

    pub fn touch(&mut self, id: u32, now: i64) -> bool {
        self.get_mut(id)
            .map(|connection| connection.last_used = Some(now))
            .is_some()
    }

    pub fn set_favorite(&mut self, id: u32, favorite: bool) -> bool {
        self.get_mut(id)
            .map(|connection| connection.favorite = favorite)
            .is_some()
    }

    pub fn move_to(&mut self, id: u32, index: usize) -> bool {
        let Some(from) = self.connections.iter().position(|c| c.id == id) else {
            return false;
        };
        let connection = self.connections.remove(from);
        let index = index.min(self.connections.len());
        self.connections.insert(index, connection);
        true
    }

    pub fn favorites(&self) -> impl Iterator<Item = &StoredConnection> {
        self.connections.iter().filter(|c| c.favorite)
    }

    pub fn recent(&self, limit: usize) -> Vec<&StoredConnection> {
        let mut used: Vec<&StoredConnection> = self
            .connections
            .iter()
            .filter(|c| c.last_used.is_some())
            .collect();
        used.sort_by_key(|connection| std::cmp::Reverse(connection.last_used));
        used.truncate(limit);
        used
    }

    pub fn groups(&self) -> Vec<&str> {
        let mut groups: Vec<&str> = self
            .connections
            .iter()
            .filter_map(|c| c.group.as_deref())
            .filter(|group| !group.trim().is_empty())
            .collect();
        groups.sort_unstable();
        groups.dedup();
        groups
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::drivers;

    fn named(name: &str) -> StoredConnection {
        let mut connection = StoredConnection::new(name, drivers::POSTGRES);
        connection.host = format!("{name}.db");
        connection
    }

    #[test]
    fn insert_assigns_increasing_ids_and_never_reuses() {
        let mut book = ConnectionBook::default();
        let a = book.insert(named("a"));
        let b = book.insert(named("b"));
        assert_eq!((a, b), (1, 2));
        book.remove(b);
        assert_eq!(book.insert(named("c")), 3);
    }

    #[test]
    fn upsert_replaces_existing_or_inserts_new() {
        let mut book = ConnectionBook::default();
        let id = book.insert(named("a"));
        let mut edited = book.get(id).unwrap().clone();
        edited.name = "renamed".into();
        assert_eq!(book.upsert(edited), id);
        assert_eq!(book.get(id).unwrap().name, "renamed");
        assert_eq!(book.upsert(named("fresh")), 2);
        assert_eq!(book.len(), 2);
    }

    #[test]
    fn decode_repairs_ids_and_skips_invalid_entries() {
        let value = serde_json::json!({
            "next_id": 1,
            "connections": [
                {"id": 5, "driver": "postgres", "name": "a"},
                {"id": 5, "driver": "mysql", "name": "dup"},
                {"id": 0, "driver": "sqlite", "name": "zero"},
                {"name": "no driver"}
            ]
        });
        let decoded = ConnectionBook::decode(value).unwrap();
        assert_eq!(decoded.skipped, 1);
        let ids: Vec<u32> = decoded.value.connections().iter().map(|c| c.id).collect();
        assert_eq!(ids, vec![5, 6, 7]);
        assert_eq!(decoded.value.next_id, 8);
    }

    #[test]
    fn recent_orders_by_last_used() {
        let mut book = ConnectionBook::default();
        let a = book.insert(named("a"));
        let b = book.insert(named("b"));
        book.insert(named("never"));
        book.touch(a, 100);
        book.touch(b, 200);
        let names: Vec<&str> = book.recent(5).iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["b", "a"]);
    }

    #[test]
    fn duplicate_and_move() {
        let mut book = ConnectionBook::default();
        let a = book.insert(named("a"));
        book.insert(named("b"));
        let copy = book.duplicate(a).unwrap();
        assert_eq!(book.get(copy).unwrap().name, "a copy");
        assert!(book.move_to(copy, 0));
        assert_eq!(book.connections()[0].id, copy);
    }
}
