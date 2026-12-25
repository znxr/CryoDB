use std::sync::Arc;

use domain::{
    ConnectionId, DocumentKind, NotificationLevel, ObjectKind, QueryDocument, QueryLanguage,
    ResultSet, SavedQuery,
};
use gpui::{EventEmitter, FocusHandle, Focusable, ScrollHandle, Subscription, Task};
use results::ResultsView;
use session::{SavedQueryStore, Session};
use ui::prelude::*;
use workspace::{Item, ItemEvent, ItemState, ItemStatus, TabContent};

use crate::{
    completion::Completion,
    document::{OpenDocument, next_document_id},
    execution::{Running, duration_label},
    target::RunScope,
    transaction::EndReason,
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
    pub(crate) pending_run: Option<RunScope>,
    pub(crate) confirm_run: Option<crate::guard::ConfirmRun>,
    pub(crate) params: Option<crate::params::ParamPrompt>,
    pub(crate) param_values: std::collections::HashMap<String, String>,
    pub(crate) pending_focus: Option<FocusHandle>,
    pub(crate) error_range: Option<std::ops::Range<usize>>,
    pub(crate) wrap: crate::code_view::WrapState,
    pub(crate) geometry: crate::code_view::GeometryCell,
    pub(crate) marked: Option<std::ops::Range<usize>>,
    pub(crate) last_failure: Option<crate::ai_fix::FailedRun>,
    pub(crate) fix: Option<crate::ai_fix::FixState>,
    pub(crate) pristine: bool,
    pub(crate) dragging: bool,
    pub(crate) flash: Option<std::ops::Range<usize>>,
    pub(crate) flash_task: Option<Task<()>>,
    pub(crate) manual_session: Option<session::db::Session>,
    pub(crate) transaction_open: bool,
    pub(crate) transaction_busy: Option<Task<()>>,
    pub(crate) databases: Option<Vec<Arc<str>>>,
    pub(crate) databases_task: Option<Task<()>>,
    pub(crate) completion: Option<Completion>,
    pub(crate) ghost: crate::ai_complete::GhostState,
    pub(crate) edits_task: Option<Task<()>>,
    pub(crate) history: crate::history::History,
    pub(crate) find: Option<crate::find::FindState>,
    pub(crate) vim: crate::vim::Vim,
    pub(crate) pending_find: bool,
    saved_id: Option<u32>,
    pub(crate) toolbar_width: ui::WidthProbe,
    pub(crate) focus_handle: FocusHandle,
    _session_events: Subscription,
    _results_events: Subscription,
    _settings: Subscription,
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
        let results = cx.new(|cx| {
            let mut view = ResultsView::new(result.clone(), cx);
            view.set_connection(Some(connection), cx);
            view
        });
        let results_events = cx.subscribe(&results, Self::results_event);
        let session = Session::global(cx);
        let session_events = cx.subscribe(&session, |item, _, event, cx| {
            item.session_event(event, cx);
        });
        cx.on_release(|item, cx| item.release_transaction(cx))
            .detach();
        let document = OpenDocument::new(QueryDocument {
            id: next_document_id(),
            kind,
            title: title.into(),
            connection,
            text: text.into(),
            dirty,
            result,
        });
        let mut this = Self {
            session,
            history: crate::history::History::new(&document),
            find: None,
            vim: Default::default(),
            pending_find: false,
            document,
            results,
            results_open: true,
            results_height: None,
            auto_commit: true,
            scroll: ScrollHandle::new(),
            running: None,
            pending_run: None,
            confirm_run: None,
            params: None,
            param_values: Default::default(),
            pending_focus: None,
            error_range: None,
            wrap: Default::default(),
            geometry: Default::default(),
            marked: None,
            last_failure: None,
            fix: None,
            pristine: false,
            dragging: false,
            flash: None,
            flash_task: None,
            manual_session: None,
            transaction_open: false,
            transaction_busy: None,
            databases: None,
            databases_task: None,
            completion: None,
            ghost: Default::default(),
            edits_task: None,
            saved_id: None,
            toolbar_width: Default::default(),
            focus_handle: cx.focus_handle(),
            _session_events: session_events,
            _results_events: results_events,
            _settings: cx.observe_global::<settings::Settings>(|item, cx| {
                item.refresh_completion(cx);
                cx.notify();
            }),
        };
        this.refresh_databases(cx);
        this
    }

    pub fn table(
        connection: ConnectionId,
        name: SharedString,
        kind: ObjectKind,
        cx: &mut Context<Self>,
    ) -> Self {
        let sql = Session::global(cx)
            .read(cx)
            .select_rows_sql(connection, &name);
        let document_kind = match kind {
            ObjectKind::Table | ObjectKind::View | ObjectKind::MaterializedView => {
                DocumentKind::Table
            }
            _ => DocumentKind::Query,
        };
        cx.spawn(async move |this, cx| {
            this.update(cx, |item, cx| item.run_all(cx)).ok();
        })
        .detach();
        Self::new(
            document_kind,
            name.as_ref(),
            connection,
            sql,
            None,
            false,
            cx,
        )
    }

    pub fn table_key(connection: ConnectionId, name: &str) -> SharedString {
        SharedString::from(format!("table:{}:{name}", connection.0))
    }

    pub(crate) fn is_saved(&self) -> bool {
        self.saved_id.is_some()
    }

    pub fn document(&self) -> &QueryDocument {
        &self.document.doc
    }

    pub(crate) fn set_connection(&mut self, connection: ConnectionId, cx: &mut Context<Self>) {
        if self.document.doc.connection != connection {
            self.end_transaction(EndReason::TargetChanged, cx);
            self.document.doc.connection = connection;
            self.results
                .update(cx, |results, cx| results.set_connection(None, cx));
            self.pending_run = None;
            self.confirm_run = None;
            self.params = None;
            self.error_range = None;
            self.databases = None;
            self.refresh_databases(cx);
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
                owner: Arc::from(t("You")),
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
                t("Query saved"),
                ui::tf(
                    "{} · Saved queries › {}",
                    &[&name, &t(session::DEFAULT_SAVED_FOLDER)],
                ),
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
    fn runs_queries(&self, _cx: &App) -> bool {
        true
    }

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

    fn can_rename(&self, _cx: &App) -> bool {
        self.document.doc.kind == DocumentKind::Query
    }

    fn rename(&mut self, title: SharedString, cx: &mut Context<Self>) {
        let title = title.trim();
        if title.is_empty() || !self.can_rename(cx) || *self.document.doc.title == *title {
            return;
        }
        let title: Arc<str> = Arc::from(title);
        self.document.doc.title = title.clone();
        if let Some(id) = self.saved_id {
            SavedQueryStore::global(cx).update(cx, |store, cx| {
                store.update(id, cx, |query| query.name = title.clone());
            });
        }
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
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
            state: if let Some(running) = self.running.as_ref() {
                let label = if running.is_cancelling() {
                    t("Cancelling…")
                } else {
                    t("Running…")
                };
                Some(ItemState::busy(label).detail(ui::tf(
                    "Running for {}.",
                    &[&duration_label(running.elapsed())],
                )))
            } else if self.document.doc.dirty {
                Some(ItemState::unsaved(t("Unsaved changes")).detail(t("Press Ctrl S to save.")))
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
        let confirm = self.render_confirm(cx);
        let params = self.render_params(cx);
        if let Some(focus) = self.pending_focus.take() {
            window.defer(cx, move |window, _| window.focus(&focus));
        }
        let fix = self.render_fix(cx);
        v_flex()
            .key_context("QueryItem")
            .on_action(
                cx.listener(|this, _: &actions::query::SwitchFocus, window, cx| {
                    this.switch_focus(window, cx)
                }),
            )
            .size_full()
            .bg(colors.editor)
            .child(toolbar)
            .children(params)
            .children(confirm)
            .children(fix)
            .child(split)
    }
}
