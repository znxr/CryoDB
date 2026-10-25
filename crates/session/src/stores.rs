use std::{sync::Arc, time::Duration};

use domain::{ConnectionId, ConsoleLevel, ConsoleLine, ExecutionStatus, HistoryEntry, SavedQuery};
use gpui::{App, AppContext, Context, Entity, EventEmitter, Global};
use storage::{HistoryFilter, LoadIssue, NewHistoryEntry, SavedQueryLibrary, Storage};

use crate::{
    mapping::{self, apply_saved_query, ensure_folder_path, status_to_storage},
    time::{clock_time, now_unix},
};

pub const DEFAULT_SAVED_FOLDER: &str = "Personal";
pub const CONSOLE_CAPACITY: usize = 5_000;
pub const HISTORY_LOAD_LIMIT: usize = storage::DEFAULT_HISTORY_CAP;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StoreEvent {
    Added,
    Changed,
}

fn report(what: &str, error: impl std::fmt::Display) {
    eprintln!("cryo: failed to {what}: {error}");
}

pub struct ConsoleStore {
    lines: Vec<ConsoleLine>,
    paused: bool,
}

struct GlobalConsoleStore(Entity<ConsoleStore>);

impl Global for GlobalConsoleStore {}

impl EventEmitter<StoreEvent> for ConsoleStore {}

impl Default for ConsoleStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ConsoleStore {
    pub fn new() -> Self {
        Self {
            lines: Vec::new(),
            paused: false,
        }
    }

    pub fn global(cx: &App) -> Entity<ConsoleStore> {
        cx.global::<GlobalConsoleStore>().0.clone()
    }

    pub fn try_global(cx: &App) -> Option<Entity<ConsoleStore>> {
        cx.try_global::<GlobalConsoleStore>()
            .map(|global| global.0.clone())
    }

    pub fn set_global(store: Entity<ConsoleStore>, cx: &mut App) {
        cx.set_global(GlobalConsoleStore(store));
    }

    pub fn lines(&self) -> &[ConsoleLine] {
        &self.lines
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn set_paused(&mut self, paused: bool, cx: &mut Context<Self>) {
        self.paused = paused;
        cx.emit(StoreEvent::Changed);
        cx.notify();
    }

    pub fn push(
        &mut self,
        level: ConsoleLevel,
        source: impl Into<Arc<str>>,
        message: impl Into<Arc<str>>,
        duration_ms: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        self.lines.push(ConsoleLine {
            time: clock_time(),
            level,
            source: source.into(),
            message: message.into(),
            duration_ms,
        });
        if self.lines.len() > CONSOLE_CAPACITY {
            let excess = self.lines.len() - CONSOLE_CAPACITY;
            self.lines.drain(..excess);
        }
        cx.emit(StoreEvent::Added);
        cx.notify();
    }

    pub fn log(
        &mut self,
        level: ConsoleLevel,
        source: impl Into<Arc<str>>,
        message: impl Into<Arc<str>>,
        duration: Option<Duration>,
        cx: &mut Context<Self>,
    ) {
        let duration_ms =
            duration.map(|duration| u32::try_from(duration.as_millis()).unwrap_or(u32::MAX));
        self.push(level, source, message, duration_ms, cx);
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.lines.clear();
        cx.emit(StoreEvent::Changed);
        cx.notify();
    }
}

pub fn console_log(
    cx: &mut App,
    level: ConsoleLevel,
    source: impl Into<Arc<str>>,
    message: impl Into<Arc<str>>,
    duration: Option<Duration>,
) {
    if let Some(console) = ConsoleStore::try_global(cx) {
        let (source, message) = (source.into(), message.into());
        console.update(cx, |console, cx| {
            console.log(level, source, message, duration, cx)
        });
    }
}

pub struct HistoryRecord {
    pub connection: ConnectionId,
    pub statement: Arc<str>,
    pub duration_ms: u32,
    pub rows: Option<u64>,
    pub status: ExecutionStatus,
    pub error: Option<Arc<str>>,
}

impl HistoryRecord {
    pub(crate) fn into_new(self, database: Option<String>, started_at: i64) -> NewHistoryEntry {
        NewHistoryEntry {
            connection_id: self.connection.0,
            database,
            statement: self.statement.to_string(),
            started_at,
            duration_ms: u64::from(self.duration_ms),
            rows: self.rows,
            status: status_to_storage(self.status),
            error: self.error.map(|error| error.to_string()),
        }
    }
}

pub struct HistoryStore {
    storage: Storage,
    entries: Vec<HistoryEntry>,
    next_id: u32,
    issue: Option<LoadIssue>,
}

struct GlobalHistoryStore(Entity<HistoryStore>);

impl Global for GlobalHistoryStore {}

impl EventEmitter<StoreEvent> for HistoryStore {}

impl HistoryStore {
    pub fn new(storage: Storage) -> Self {
        let mut store = Self {
            storage,
            entries: Vec::new(),
            next_id: 1,
            issue: None,
        };
        store.issue = store.load();
        store
    }

    fn load(&mut self) -> Option<LoadIssue> {
        let issue = match self.storage.prepare_history() {
            Ok(loaded) => loaded.issue,
            Err(error) => {
                report("prepare the query history", error);
                None
            }
        };
        let now = now_unix();
        self.entries = match self
            .storage
            .history(&HistoryFilter::recent(HISTORY_LOAD_LIMIT))
        {
            Ok(entries) => entries
                .iter()
                .rev()
                .map(|entry| mapping::history_entry(entry, now))
                .collect(),
            Err(error) => {
                report("read the query history", error);
                Vec::new()
            }
        };
        self.entries.sort_by(|a, b| {
            b.started_at
                .cmp(&a.started_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        self.next_id = self.entries.iter().map(|entry| entry.id).max().unwrap_or(0) + 1;
        issue
    }

    pub fn take_load_issue(&mut self) -> Option<LoadIssue> {
        self.issue.take()
    }

    pub fn global(cx: &App) -> Entity<HistoryStore> {
        cx.global::<GlobalHistoryStore>().0.clone()
    }

    pub fn try_global(cx: &App) -> Option<Entity<HistoryStore>> {
        cx.try_global::<GlobalHistoryStore>()
            .map(|global| global.0.clone())
    }

    pub fn set_global(store: Entity<HistoryStore>, cx: &mut App) {
        cx.set_global(GlobalHistoryStore(store));
    }

    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.load();
        cx.emit(StoreEvent::Changed);
        cx.notify();
    }

    pub fn refresh_labels(&mut self, cx: &mut Context<Self>) {
        let now = now_unix();
        let mut changed = false;
        for entry in &mut self.entries {
            let time = crate::time::history_time_label(entry.started_at, now);
            let day = crate::time::history_day(entry.started_at, now);
            if entry.time != time || entry.day != day {
                entry.time = time;
                entry.day = day;
                changed = true;
            }
        }
        if changed {
            cx.emit(StoreEvent::Changed);
            cx.notify();
        }
    }

    pub fn record(&mut self, record: HistoryRecord, cx: &mut Context<Self>) -> u32 {
        let started_at = now_unix() - i64::from(record.duration_ms / 1_000);
        let fallback = HistoryEntry {
            id: self.next_id,
            connection: record.connection,
            statement: record.statement.clone(),
            time: crate::time::history_time_label(started_at, now_unix()),
            day: crate::time::history_day(started_at, now_unix()),
            started_at,
            database: None,
            duration_ms: record.duration_ms,
            rows: record.rows,
            status: record.status,
            error: record.error.clone(),
        };
        match self
            .storage
            .record_history(record.into_new(None, started_at))
        {
            Ok(stored) => {
                let id = stored.id;
                self.insert_recorded(vec![stored], cx);
                id
            }
            Err(error) => {
                report("save a history entry", error);
                let id = fallback.id;
                self.next_id = id + 1;
                self.entries.insert(0, fallback);
                cx.emit(StoreEvent::Added);
                cx.notify();
                id
            }
        }
    }

    pub fn insert_recorded(&mut self, stored: Vec<storage::HistoryEntry>, cx: &mut Context<Self>) {
        if stored.is_empty() {
            return;
        }
        let now = now_unix();
        for entry in &stored {
            self.next_id = self.next_id.max(entry.id + 1);
            self.entries.insert(0, mapping::history_entry(entry, now));
        }
        if self.entries.len() > HISTORY_LOAD_LIMIT {
            self.entries.truncate(HISTORY_LOAD_LIMIT);
        }
        cx.emit(StoreEvent::Added);
        cx.notify();
    }

    pub fn remove(&mut self, id: u32, cx: &mut Context<Self>) {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.id != id);
        if self.entries.len() != before {
            if let Err(error) = self.storage.remove_history(&[id]) {
                report("remove a history entry", error);
            }
            cx.emit(StoreEvent::Changed);
            cx.notify();
        }
    }

    pub fn clear_connection(&mut self, connection: ConnectionId, cx: &mut Context<Self>) {
        if let Err(error) = self.storage.clear_history(Some(connection.0)) {
            report("clear the query history", error);
        }
        self.entries.retain(|entry| entry.connection != connection);
        cx.emit(StoreEvent::Changed);
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.storage.clear_history(None) {
            report("clear the query history", error);
        }
        self.entries.clear();
        cx.emit(StoreEvent::Changed);
        cx.notify();
    }
}

pub struct SavedQueryStore {
    storage: Storage,
    library: SavedQueryLibrary,
    queries: Vec<SavedQuery>,
    issue: Option<LoadIssue>,
}

struct GlobalSavedQueryStore(Entity<SavedQueryStore>);

impl Global for GlobalSavedQueryStore {}

impl EventEmitter<StoreEvent> for SavedQueryStore {}

impl SavedQueryStore {
    pub fn new(storage: Storage) -> Self {
        let loaded = storage.load_saved_queries();
        let mut store = Self {
            storage,
            library: loaded.value,
            queries: Vec::new(),
            issue: loaded.issue,
        };
        store.rebuild();
        store
    }

    pub fn take_load_issue(&mut self) -> Option<LoadIssue> {
        self.issue.take()
    }

    fn rebuild(&mut self) {
        let now = now_unix();
        let mut queries: Vec<SavedQuery> = self
            .library
            .queries()
            .iter()
            .map(|query| mapping::saved_query(&self.library, query, now))
            .collect();
        queries.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        self.queries = queries;
    }

    fn persist(&mut self, event: StoreEvent, cx: &mut Context<Self>) {
        if let Err(error) = self.storage.save_saved_queries(&self.library) {
            report("save the saved queries", error);
        }
        self.rebuild();
        cx.emit(event);
        cx.notify();
    }

    pub fn global(cx: &App) -> Entity<SavedQueryStore> {
        cx.global::<GlobalSavedQueryStore>().0.clone()
    }

    pub fn try_global(cx: &App) -> Option<Entity<SavedQueryStore>> {
        cx.try_global::<GlobalSavedQueryStore>()
            .map(|global| global.0.clone())
    }

    pub fn set_global(store: Entity<SavedQueryStore>, cx: &mut App) {
        cx.set_global(GlobalSavedQueryStore(store));
    }

    pub fn queries(&self) -> &[SavedQuery] {
        &self.queries
    }

    pub fn library(&self) -> &SavedQueryLibrary {
        &self.library
    }

    pub fn folders(&self) -> Vec<Arc<str>> {
        let mut folders: Vec<Arc<str>> = Vec::new();
        for query in &self.queries {
            if !folders.contains(&query.folder) {
                folders.push(query.folder.clone());
            }
        }
        for folder in self.library.folders() {
            let path: Arc<str> = self.library.folder_path(folder.id).into();
            if !folders.contains(&path) {
                folders.push(path);
            }
        }
        folders
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.library = self.storage.load_saved_queries().value;
        self.rebuild();
        cx.emit(StoreEvent::Changed);
        cx.notify();
    }

    pub fn refresh_labels(&mut self, cx: &mut Context<Self>) {
        self.rebuild();
        cx.notify();
    }

    pub fn create_folder(&mut self, path: &str, cx: &mut Context<Self>) -> Option<u32> {
        let id = ensure_folder_path(&mut self.library, path, now_unix());
        self.persist(StoreEvent::Changed, cx);
        id
    }

    pub fn save(&mut self, query: SavedQuery, cx: &mut Context<Self>) -> u32 {
        let now = now_unix();
        let folder_id = ensure_folder_path(&mut self.library, &query.folder, now);
        let id = self.library.add_query(
            storage::NewSavedQuery {
                name: query.name.to_string(),
                description: query.description.to_string(),
                statement: query.statement.to_string(),
                folder_id,
                connection_id: query.connection.map(|id| id.0),
                tags: query.tags.iter().map(ToString::to_string).collect(),
                starred: query.starred,
            },
            now,
        );
        self.persist(StoreEvent::Added, cx);
        id
    }

    pub fn update(
        &mut self,
        id: u32,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut SavedQuery),
    ) -> bool {
        let Some(mut query) = self.queries.iter().find(|query| query.id == id).cloned() else {
            return false;
        };
        update(&mut query);
        let Some(mut stored) = self.library.query(id).cloned() else {
            return false;
        };
        let now = now_unix();
        apply_saved_query(&mut self.library, &mut stored, &query, now);
        self.library.update_query(id, now, |slot| *slot = stored);
        self.persist(StoreEvent::Changed, cx);
        true
    }

    pub fn remove(&mut self, id: u32, cx: &mut Context<Self>) -> Option<SavedQuery> {
        let removed = self.queries.iter().find(|query| query.id == id).cloned()?;
        self.library.remove_query(id);
        self.persist(StoreEvent::Changed, cx);
        Some(removed)
    }
}

pub(crate) fn init_stores(storage: &Storage, cx: &mut App) -> Vec<LoadIssue> {
    let console = cx.new(|_| ConsoleStore::new());
    ConsoleStore::set_global(console, cx);
    let history = cx.new(|_| HistoryStore::new(storage.clone()));
    let saved = cx.new(|_| SavedQueryStore::new(storage.clone()));
    let issues = [
        history.update(cx, |store, _| store.take_load_issue()),
        saved.update(cx, |store, _| store.take_load_issue()),
    ];
    HistoryStore::set_global(history, cx);
    SavedQueryStore::set_global(saved, cx);
    issues.into_iter().flatten().collect()
}
