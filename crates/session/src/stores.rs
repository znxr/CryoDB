use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use domain::{
    ConnectionId, ConsoleLevel, ConsoleLine, ExecutionStatus, HistoryDay, HistoryEntry, SavedQuery,
};
use gpui::{App, Context, Entity, EventEmitter, Global};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StoreEvent {
    Added,
    Changed,
}

pub fn clock_time() -> Arc<str> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let millis = elapsed.subsec_millis();
    let secs = elapsed.as_secs() % 86_400;
    format!(
        "{:02}:{:02}:{:02}.{millis:03}",
        secs / 3_600,
        secs % 3_600 / 60,
        secs % 60
    )
    .into()
}

pub struct ConsoleStore {
    lines: Vec<ConsoleLine>,
    paused: bool,
}

struct GlobalConsoleStore(Entity<ConsoleStore>);

impl Global for GlobalConsoleStore {}

impl EventEmitter<StoreEvent> for ConsoleStore {}

impl ConsoleStore {
    pub fn new(lines: Vec<ConsoleLine>) -> Self {
        Self {
            lines,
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
        cx.emit(StoreEvent::Added);
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.lines.clear();
        cx.emit(StoreEvent::Changed);
        cx.notify();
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

pub struct HistoryStore {
    entries: Vec<HistoryEntry>,
    next_id: u32,
}

struct GlobalHistoryStore(Entity<HistoryStore>);

impl Global for GlobalHistoryStore {}

impl EventEmitter<StoreEvent> for HistoryStore {}

impl HistoryStore {
    pub fn new(entries: Vec<HistoryEntry>) -> Self {
        let next_id = entries.iter().map(|entry| entry.id).max().unwrap_or(0) + 1;
        Self { entries, next_id }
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

    pub fn record(&mut self, record: HistoryRecord, cx: &mut Context<Self>) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        let time = clock_time();
        self.entries.insert(
            0,
            HistoryEntry {
                id,
                connection: record.connection,
                statement: record.statement,
                time: time[..5].into(),
                day: HistoryDay::Today,
                duration_ms: record.duration_ms,
                rows: record.rows,
                status: record.status,
                error: record.error,
            },
        );
        cx.emit(StoreEvent::Added);
        cx.notify();
        id
    }

    pub fn remove(&mut self, id: u32, cx: &mut Context<Self>) {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.id != id);
        if self.entries.len() != before {
            cx.emit(StoreEvent::Changed);
            cx.notify();
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.entries.clear();
        cx.emit(StoreEvent::Changed);
        cx.notify();
    }
}

pub struct SavedQueryStore {
    queries: Vec<SavedQuery>,
    next_id: u32,
}

struct GlobalSavedQueryStore(Entity<SavedQueryStore>);

impl Global for GlobalSavedQueryStore {}

impl EventEmitter<StoreEvent> for SavedQueryStore {}

impl SavedQueryStore {
    pub fn new(queries: Vec<SavedQuery>) -> Self {
        let next_id = queries.iter().map(|query| query.id).max().unwrap_or(0) + 1;
        Self { queries, next_id }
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

    pub fn get(&self, id: u32) -> Option<&SavedQuery> {
        self.queries.iter().find(|query| query.id == id)
    }

    pub fn folders(&self) -> Vec<Arc<str>> {
        let mut folders: Vec<Arc<str>> = Vec::new();
        for query in &self.queries {
            if !folders.contains(&query.folder) {
                folders.push(query.folder.clone());
            }
        }
        folders
    }

    pub fn save(&mut self, mut query: SavedQuery, cx: &mut Context<Self>) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        query.id = id;
        self.queries.insert(0, query);
        cx.emit(StoreEvent::Added);
        cx.notify();
        id
    }

    pub fn update(
        &mut self,
        id: u32,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut SavedQuery),
    ) -> bool {
        let Some(query) = self.queries.iter_mut().find(|query| query.id == id) else {
            return false;
        };
        update(query);
        cx.emit(StoreEvent::Changed);
        cx.notify();
        true
    }

    pub fn remove(&mut self, id: u32, cx: &mut Context<Self>) -> Option<SavedQuery> {
        let ix = self.queries.iter().position(|query| query.id == id)?;
        let removed = self.queries.remove(ix);
        cx.emit(StoreEvent::Changed);
        cx.notify();
        Some(removed)
    }
}
