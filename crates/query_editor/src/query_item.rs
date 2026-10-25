use std::sync::Arc;

use domain::{
    ConnectionId, DocumentKind, NotificationLevel, ObjectKind, QueryDocument, QueryLanguage,
    ResultSet, SavedQuery, fixtures,
};
use gpui::{EventEmitter, FocusHandle, Focusable, ScrollHandle};
use results::ResultsView;
use session::{SavedQueryStore, Session};
use ui::prelude::*;
use workspace::{Item, ItemEvent, ItemState, ItemStatus, TabContent};

use crate::{
    completion::Completion,
    document::{OpenDocument, next_document_id},
    execution::Running,
};

pub struct QueryItem {
    pub(crate) session: Entity<Session>,
    pub(crate) document: OpenDocument,
    pub(crate) results: Entity<ResultsView>,
    pub(crate) results_open: bool,
    pub(crate) results_height: Option<Pixels>,
    pub(crate) auto_commit: bool,
    pub(crate) scroll: ScrollHandle,
    pub(crate) running: Option<Running>,
    pub(crate) database: Option<SharedString>,
    pub(crate) completion: Option<Completion>,
    saved_id: Option<u32>,
    pub(crate) focus_handle: FocusHandle,
}

impl EventEmitter<ItemEvent> for QueryItem {}

impl Focusable for QueryItem {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl QueryItem {
    pub fn new(
        kind: DocumentKind,
        title: impl Into<Arc<str>>,
        connection: ConnectionId,
        text: impl Into<Arc<str>>,
        result: Option<Arc<dyn ResultSet>>,
        dirty: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let results = cx.new(|cx| ResultsView::new(result.clone(), cx));
        Self {
            session: Session::global(cx),
            document: OpenDocument::new(QueryDocument {
                id: next_document_id(),
                kind,
                title: title.into(),
                connection,
                text: text.into(),
                dirty,
                result,
            }),
            results,
            results_open: true,
            results_height: None,
            auto_commit: true,
            scroll: ScrollHandle::new(),
            running: None,
            database: None,
            completion: None,
            saved_id: None,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn table(
        connection: ConnectionId,
        name: SharedString,
        kind: ObjectKind,
        cx: &mut Context<Self>,
    ) -> Self {
        let language = Session::global(cx)
            .read(cx)
            .connection(connection)
            .map_or(QueryLanguage::Sql, |connection| {
                connection.driver.info().language
            });
        let document_kind = match kind {
            ObjectKind::Table | ObjectKind::View | ObjectKind::MaterializedView => {
                DocumentKind::Table
            }
            _ => DocumentKind::Query,
        };
        Self::new(
            document_kind,
            name.as_ref(),
            connection,
            fixtures::select_all(&name, language),
            Some(fixtures::dataset_for(&name)),
            false,
            cx,
        )
    }

    pub fn table_key(connection: ConnectionId, name: &str) -> SharedString {
        SharedString::from(format!("table:{}:{name}", connection.0))
    }

    pub fn document(&self) -> &QueryDocument {
        &self.document.doc
    }

    pub(crate) fn set_connection(&mut self, connection: ConnectionId, cx: &mut Context<Self>) {
        if self.document.doc.connection != connection {
            self.document.doc.connection = connection;
            self.database = None;
            self.refresh_completion(cx);
            cx.emit(ItemEvent::UpdateTab);
            cx.notify();
        }
    }

    pub fn toggle_results(&mut self, cx: &mut Context<Self>) {
        self.results_open = !self.results_open;
        cx.notify();
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        let doc = &self.document.doc;
        let name = doc.title.clone();
        let statement = doc.text.clone();
        let connection = doc.connection;
        let store = SavedQueryStore::global(cx);
        let updated = self.saved_id.is_some_and(|id| {
            store.update(cx, |store, cx| {
                store.update(id, cx, |query| {
                    query.statement = statement.clone();
                    query.connection = Some(connection);
                    query.updated = Arc::from("now");
                })
            })
        });
        if !updated {
            let query = SavedQuery {
                id: 0,
                folder: Arc::from(session::DEFAULT_SAVED_FOLDER),
                name: name.clone(),
                description: Arc::from(""),
                statement,
                connection: Some(connection),
                tags: Vec::new(),
                shared: false,
                starred: false,
                owner: Arc::from("You"),
                updated: Arc::from("now"),
                updated_at: session::now_unix(),
            };
            let id = store.update(cx, |store, cx| store.save(query, cx));
            self.saved_id = Some(id);
        }
        self.document.doc.dirty = false;
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
        if !updated {
            session::notify(
                cx,
                NotificationLevel::Success,
                "Query saved",
                format!("{name} · Saved queries › {}", session::DEFAULT_SAVED_FOLDER),
            );
        }
    }

    pub(crate) fn language_of(&self, cx: &App) -> Option<QueryLanguage> {
        self.session
            .read(cx)
            .connection(self.document.doc.connection)
            .map(|connection| connection.driver.info().language)
    }
}

impl Item for QueryItem {
    fn tab_content(&self, cx: &App) -> TabContent {
        let doc = &self.document.doc;
        let (icon, color) = domain_ui::document_icon(doc.kind);
        let connection = self
            .session
            .read(cx)
            .connection(doc.connection)
            .map(|connection| SharedString::from(&connection.name));
        let content = TabContent::new(SharedString::from(&doc.title))
            .icon(icon, color)
            .dirty(doc.dirty);
        match connection {
            Some(connection) => content.tooltip(format!("{} · {connection}", doc.title)),
            None => content,
        }
    }

    fn dedup_key(&self, _cx: &App) -> Option<SharedString> {
        let doc = &self.document.doc;
        (doc.kind == DocumentKind::Table).then(|| Self::table_key(doc.connection, &doc.title))
    }

    fn connection(&self, _cx: &App) -> Option<ConnectionId> {
        Some(self.document.doc.connection)
    }

    fn status(&self, cx: &App) -> ItemStatus {
        let cursor = self.document.cursor;
        ItemStatus {
            rows: self.results.read(cx).row_count(),
            cursor: Some((cursor.line + 1, cursor.column + 1)),
            language: self
                .language_of(cx)
                .map(|language| SharedString::from(language.label())),
            state: if self.running.is_some() {
                Some(ItemState::busy("Running…").detail("The statement is still executing."))
            } else if self.document.doc.dirty {
                Some(ItemState::unsaved("Unsaved changes").detail("Press Ctrl S to save."))
            } else {
                None
            },
            ..ItemStatus::default()
        }
    }
}

impl Render for QueryItem {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let toolbar = self.render_toolbar(cx);
        let split = self.render_split(window, cx);
        v_flex()
            .key_context("QueryItem")
            .size_full()
            .bg(colors.editor)
            .child(toolbar)
            .child(split)
    }
}
