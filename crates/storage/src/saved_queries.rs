use std::collections::{BTreeSet, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::document::{Decoded, decode_items};

pub(crate) const SAVED_QUERIES_FILE: &str = "saved_queries.json";
pub(crate) const SAVED_QUERIES_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedFolder {
    pub id: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<u32>,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedQuery {
    pub id: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub statement: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default)]
    pub starred: bool,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewSavedQuery {
    pub name: String,
    pub description: String,
    pub statement: String,
    pub folder_id: Option<u32>,
    pub connection_id: Option<u32>,
    pub tags: Vec<String>,
    pub starred: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedQueryLibrary {
    #[serde(default)]
    next_folder_id: u32,
    #[serde(default)]
    next_query_id: u32,
    #[serde(default)]
    folders: Vec<SavedFolder>,
    #[serde(default)]
    queries: Vec<SavedQuery>,
}

#[derive(Deserialize)]
struct RawLibrary {
    #[serde(default)]
    next_folder_id: u32,
    #[serde(default)]
    next_query_id: u32,
    #[serde(default)]
    folders: Vec<Value>,
    #[serde(default)]
    queries: Vec<Value>,
}

fn normalize_tags(tags: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    tags.into_iter()
        .map(|tag| tag.trim().to_string())
        .filter(|tag| !tag.is_empty() && seen.insert(tag.to_lowercase()))
        .collect()
}

impl SavedQueryLibrary {
    pub(crate) fn decode(value: Value) -> Result<Decoded<Self>, String> {
        let raw: RawLibrary = serde_json::from_value(value).map_err(|error| error.to_string())?;
        let (folders, skipped_folders) = decode_items(raw.folders);
        let (queries, skipped_queries) = decode_items(raw.queries);
        let mut library = Self {
            next_folder_id: raw.next_folder_id,
            next_query_id: raw.next_query_id,
            folders,
            queries,
        };
        library.normalize();
        Ok(Decoded {
            value: library,
            skipped: skipped_folders + skipped_queries,
        })
    }

    fn normalize(&mut self) {
        let max_folder = self.folders.iter().map(|f| f.id).max().unwrap_or(0);
        let max_query = self.queries.iter().map(|q| q.id).max().unwrap_or(0);
        self.next_folder_id = self.next_folder_id.max(max_folder.saturating_add(1)).max(1);
        self.next_query_id = self.next_query_id.max(max_query.saturating_add(1)).max(1);
        let folder_ids: HashSet<u32> = self.folders.iter().map(|f| f.id).collect();
        for folder in &mut self.folders {
            if folder
                .parent_id
                .is_some_and(|parent| !folder_ids.contains(&parent) || parent == folder.id)
            {
                folder.parent_id = None;
            }
        }
        for query in &mut self.queries {
            if query.folder_id.is_some_and(|id| !folder_ids.contains(&id)) {
                query.folder_id = None;
            }
        }
    }

    pub fn folders(&self) -> &[SavedFolder] {
        &self.folders
    }

    pub fn queries(&self) -> &[SavedQuery] {
        &self.queries
    }

    pub fn folder(&self, id: u32) -> Option<&SavedFolder> {
        self.folders.iter().find(|f| f.id == id)
    }

    pub fn query(&self, id: u32) -> Option<&SavedQuery> {
        self.queries.iter().find(|q| q.id == id)
    }

    pub fn find_folder(&self, name: &str, parent_id: Option<u32>) -> Option<&SavedFolder> {
        self.folders
            .iter()
            .find(|f| f.parent_id == parent_id && f.name.eq_ignore_ascii_case(name.trim()))
    }

    pub fn add_folder(&mut self, name: impl Into<String>, parent_id: Option<u32>, now: i64) -> u32 {
        let id = self.next_folder_id.max(1);
        self.next_folder_id = id.saturating_add(1);
        let parent_id = parent_id.filter(|parent| self.folder(*parent).is_some());
        self.folders.push(SavedFolder {
            id,
            name: name.into().trim().to_string(),
            parent_id,
            created_at: now,
        });
        id
    }

    pub fn ensure_folder(&mut self, name: &str, parent_id: Option<u32>, now: i64) -> u32 {
        match self.find_folder(name, parent_id) {
            Some(folder) => folder.id,
            None => self.add_folder(name, parent_id, now),
        }
    }

    pub fn rename_folder(&mut self, id: u32, name: impl Into<String>) -> bool {
        match self.folders.iter_mut().find(|f| f.id == id) {
            Some(folder) => {
                folder.name = name.into().trim().to_string();
                true
            }
            None => false,
        }
    }

    pub fn move_folder(&mut self, id: u32, parent_id: Option<u32>) -> bool {
        if self.folder(id).is_none()
            || parent_id
                .is_some_and(|parent| self.folder(parent).is_none() || self.is_within(parent, id))
        {
            return false;
        }
        if let Some(folder) = self.folders.iter_mut().find(|f| f.id == id) {
            folder.parent_id = parent_id;
        }
        true
    }

    fn is_within(&self, mut folder_id: u32, ancestor: u32) -> bool {
        let mut steps = 0;
        loop {
            if folder_id == ancestor {
                return true;
            }
            match self.folder(folder_id).and_then(|f| f.parent_id) {
                Some(parent) if steps < self.folders.len() => {
                    folder_id = parent;
                    steps += 1;
                }
                _ => return false,
            }
        }
    }

    pub fn remove_folder(&mut self, id: u32) -> Option<SavedFolder> {
        let index = self.folders.iter().position(|f| f.id == id)?;
        let removed = self.folders.remove(index);
        for folder in &mut self.folders {
            if folder.parent_id == Some(id) {
                folder.parent_id = removed.parent_id;
            }
        }
        for query in &mut self.queries {
            if query.folder_id == Some(id) {
                query.folder_id = removed.parent_id;
            }
        }
        Some(removed)
    }

    pub fn folder_path(&self, id: u32) -> String {
        let mut names = Vec::new();
        let mut current = self.folder(id);
        while let Some(folder) = current {
            if names.len() > self.folders.len() {
                break;
            }
            names.push(folder.name.as_str());
            current = folder.parent_id.and_then(|parent| self.folder(parent));
        }
        names.reverse();
        names.join(" / ")
    }

    pub fn add_query(&mut self, new: NewSavedQuery, now: i64) -> u32 {
        let id = self.next_query_id.max(1);
        self.next_query_id = id.saturating_add(1);
        let folder_id = new
            .folder_id
            .filter(|folder| self.folder(*folder).is_some());
        self.queries.push(SavedQuery {
            id,
            name: new.name.trim().to_string(),
            description: new.description,
            statement: new.statement,
            folder_id,
            connection_id: new.connection_id,
            tags: normalize_tags(new.tags),
            starred: new.starred,
            created_at: now,
            updated_at: now,
        });
        id
    }

    pub fn update_query(&mut self, id: u32, now: i64, edit: impl FnOnce(&mut SavedQuery)) -> bool {
        let valid_folders: HashSet<u32> = self.folders.iter().map(|f| f.id).collect();
        let Some(query) = self.queries.iter_mut().find(|q| q.id == id) else {
            return false;
        };
        edit(query);
        query.id = id;
        query.tags = normalize_tags(std::mem::take(&mut query.tags));
        if query
            .folder_id
            .is_some_and(|folder| !valid_folders.contains(&folder))
        {
            query.folder_id = None;
        }
        query.updated_at = now;
        true
    }

    pub fn set_starred(&mut self, id: u32, starred: bool, now: i64) -> bool {
        self.update_query(id, now, |query| query.starred = starred)
    }

    pub fn remove_query(&mut self, id: u32) -> Option<SavedQuery> {
        let index = self.queries.iter().position(|q| q.id == id)?;
        Some(self.queries.remove(index))
    }

    pub fn in_folder(&self, folder_id: Option<u32>) -> impl Iterator<Item = &SavedQuery> {
        self.queries
            .iter()
            .filter(move |q| q.folder_id == folder_id)
    }

    pub fn starred(&self) -> impl Iterator<Item = &SavedQuery> {
        self.queries.iter().filter(|q| q.starred)
    }

    pub fn with_tag<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = &'a SavedQuery> + 'a {
        self.queries
            .iter()
            .filter(move |q| q.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)))
    }

    pub fn for_connection(&self, connection_id: u32) -> impl Iterator<Item = &SavedQuery> {
        self.queries
            .iter()
            .filter(move |q| q.connection_id == Some(connection_id))
    }

    pub fn tags(&self) -> BTreeSet<&str> {
        self.queries
            .iter()
            .flat_map(|q| q.tags.iter().map(String::as_str))
            .collect()
    }

    pub fn search(&self, text: &str) -> Vec<&SavedQuery> {
        let needle = text.trim().to_lowercase();
        if needle.is_empty() {
            return self.queries.iter().collect();
        }
        self.queries
            .iter()
            .filter(|q| {
                q.name.to_lowercase().contains(&needle)
                    || q.description.to_lowercase().contains(&needle)
                    || q.statement.to_lowercase().contains(&needle)
                    || q.tags.iter().any(|t| t.to_lowercase().contains(&needle))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_query(name: &str, folder_id: Option<u32>) -> NewSavedQuery {
        NewSavedQuery {
            name: name.into(),
            statement: format!("select '{name}'"),
            folder_id,
            tags: vec!["Report".into(), " report ".into(), "daily".into()],
            ..NewSavedQuery::default()
        }
    }

    #[test]
    fn crud_with_timestamps_and_tags() {
        let mut library = SavedQueryLibrary::default();
        let folder = library.add_folder("Reports", None, 10);
        let id = library.add_query(new_query("revenue", Some(folder)), 10);
        let query = library.query(id).unwrap();
        assert_eq!(query.tags, vec!["Report", "daily"]);
        assert_eq!((query.created_at, query.updated_at), (10, 10));
        assert!(library.set_starred(id, true, 20));
        let query = library.query(id).unwrap();
        assert!(query.starred);
        assert_eq!(query.updated_at, 20);
        assert_eq!(library.with_tag("REPORT").count(), 1);
        assert_eq!(library.search("revenue").len(), 1);
        assert!(library.remove_query(id).is_some());
        assert!(library.query(id).is_none());
    }

    #[test]
    fn removing_folder_reparents_children() {
        let mut library = SavedQueryLibrary::default();
        let root = library.add_folder("Root", None, 0);
        let child = library.add_folder("Child", Some(root), 0);
        let grandchild = library.add_folder("Leaf", Some(child), 0);
        let query = library.add_query(new_query("q", Some(child)), 0);
        assert_eq!(library.folder_path(grandchild), "Root / Child / Leaf");
        library.remove_folder(child);
        assert_eq!(library.folder(grandchild).unwrap().parent_id, Some(root));
        assert_eq!(library.query(query).unwrap().folder_id, Some(root));
    }

    #[test]
    fn move_folder_rejects_cycles() {
        let mut library = SavedQueryLibrary::default();
        let a = library.add_folder("A", None, 0);
        let b = library.add_folder("B", Some(a), 0);
        assert!(!library.move_folder(a, Some(b)));
        assert!(!library.move_folder(a, Some(a)));
        assert!(library.move_folder(b, None));
    }

    #[test]
    fn decode_drops_dangling_folder_references() {
        let value = serde_json::json!({
            "folders": [{"id": 2, "name": "x", "parent_id": 99}],
            "queries": [
                {"id": 4, "name": "q", "statement": "select 1", "folder_id": 77},
                {"id": "bad"}
            ]
        });
        let decoded = SavedQueryLibrary::decode(value).unwrap();
        assert_eq!(decoded.skipped, 1);
        let mut library = decoded.value;
        assert_eq!(library.folders()[0].parent_id, None);
        assert_eq!(library.queries()[0].folder_id, None);
        assert_eq!(library.add_query(NewSavedQuery::default(), 0), 5);
        assert_eq!(library.add_folder("y", None, 0), 3);
    }
}
