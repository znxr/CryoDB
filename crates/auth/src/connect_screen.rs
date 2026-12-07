use std::collections::HashSet;

use actions::{menu::Cancel, workspace::NewConnection};
use domain::{ConnectionId, DriverKind, Environment};
use gpui::{DragMoveEvent, FocusHandle, Focusable, ScrollHandle, Subscription, Task, WeakEntity};
use session::Session;
use ui::{DraggedResize, ResizeHandle, prelude::*};
use workspace::{DockPosition, Workspace};

use crate::{
    Connect, FocusNextField, FocusPreviousField, FocusSearch, NextDriver, PreviousDriver,
    SaveConnection, SelectNextConnection, SelectPreviousConnection, TestConnection, ToggleSections,
    form::{CARD_GUTTER, CARD_HEIGHT, CARD_WIDTH},
    guard,
    model::{Field, FormState, Section},
    sidebar::{SIDEBAR_MAX_WIDTH, SIDEBAR_MIN_WIDTH, SIDEBAR_RESIZE_ID, SIDEBAR_WIDTH},
    state::ConnectStore,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Pending {
    Test,
    Connect(ConnectionId),
}

#[derive(Clone, Debug)]
pub(crate) struct TestResult {
    pub ok: bool,
    pub title: SharedString,
    pub detail: SharedString,
}

pub(crate) struct ParamRow {
    pub key: Entity<TextInput>,
    pub value: Entity<TextInput>,
    _subscriptions: [Subscription; 2],
}

pub struct ConnectScreen {
    focus_handle: FocusHandle,
    pub(crate) workspace: WeakEntity<Workspace>,
    pub(crate) session: Entity<Session>,
    pub(crate) search: Entity<TextInput>,
    pub(crate) query: String,
    inputs: Vec<Entity<TextInput>>,
    password_plain: Entity<TextInput>,
    pub(crate) show_password: bool,
    pub(crate) params: Vec<ParamRow>,
    pub(crate) form: FormState,
    pub(crate) selected: Option<ConnectionId>,
    pub(crate) collapsed: HashSet<Section>,
    pub(crate) errors: Vec<(Field, SharedString)>,
    pub(crate) pending: Option<Pending>,
    pub(crate) result: Option<TestResult>,
    pub(crate) scroll: ScrollHandle,
    pub(crate) card_scroll: ScrollHandle,
    pub(crate) card_width: Pixels,
    pub(crate) card_top: Pixels,
    pub(crate) advanced_open: bool,
    pub(crate) can_return: bool,
    pub(crate) url_copied: bool,
    pub(crate) picker_open: bool,
    pub(crate) sidebar_open: bool,
    pub(crate) sidebar_width: Option<Pixels>,
    pub(crate) task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for ConnectScreen {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ConnectScreen {
    pub fn new(
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let session = Session::global(cx);
        let search = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder(t("Search connections"))
                .icon(IconName::Search)
                .compact()
        });
        let inputs: Vec<Entity<TextInput>> = Field::ALL
            .iter()
            .map(|field| cx.new(|cx| field.build(TextInput::new(cx))))
            .collect();
        let password_plain = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder(t("Password"))
                .icon(IconName::Eye)
                .compact()
        });

        let focus_handle = cx.focus_handle();
        let mut subscriptions = vec![
            cx.on_focus(&focus_handle, window, |this, window, cx| {
                this.focus_initial(window, cx)
            }),
            cx.observe(&session, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &search,
                window,
                |this, input, event, window, cx| match event {
                    TextInputEvent::Changed => {
                        this.query = input.read(cx).text().trim().to_lowercase();
                        cx.notify();
                    }
                    TextInputEvent::Submitted => this.open_first_match(window, cx),
                },
            ),
        ];
        for (field, input) in Field::ALL.iter().copied().zip(&inputs) {
            subscriptions.push(Self::watch(field, input, window, cx));
        }
        subscriptions.push(Self::watch(Field::Password, &password_plain, window, cx));

        let mut this = Self {
            focus_handle,
            workspace,
            session: session.clone(),
            search,
            query: String::new(),
            inputs,
            password_plain,
            show_password: false,
            params: Vec::new(),
            form: FormState::new(DriverKind::Postgres, Environment::Development).with_settings(cx),
            selected: None,
            collapsed: HashSet::new(),
            errors: Vec::new(),
            pending: None,
            result: None,
            scroll: ScrollHandle::new(),
            card_scroll: ScrollHandle::new(),
            card_width: CARD_WIDTH,
            card_top: px(40.),
            advanced_open: false,
            can_return: false,
            url_copied: false,
            picker_open: false,
            sidebar_open: true,
            sidebar_width: None,
            task: None,
            _subscriptions: subscriptions,
        };

        let store = ConnectStore::global(cx);
        let initial = session
            .read(cx)
            .connections()
            .iter()
            .min_by_key(|connection| store.recency(connection.id))
            .map(|connection| connection.id);
        match initial {
            Some(id) => this.load(id, window, cx),
            None => this.reset(DriverKind::Postgres, window, cx),
        }
        cx.on_next_frame(window, |this, window, cx| this.focus_initial(window, cx));
        this
    }

    fn watch(
        field: Field,
        input: &Entity<TextInput>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            input,
            window,
            move |this, _, event, window, cx| match event {
                TextInputEvent::Changed => this.field_changed(field, cx),
                TextInputEvent::Submitted if field != Field::StartupSql => this.connect(window, cx),
                TextInputEvent::Submitted => {}
            },
        )
    }

    pub(crate) fn param_row(
        key: &str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ParamRow {
        let key = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder("parameter")
                .with_text(key)
                .mono()
                .compact()
        });
        let value = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder("value")
                .with_text(value)
                .mono()
                .compact()
        });
        let subscriptions = [&key, &value].map(|input| {
            cx.subscribe_in(input, window, |this, _, event, window, cx| match event {
                TextInputEvent::Changed => cx.notify(),
                TextInputEvent::Submitted => this.connect(window, cx),
            })
        });
        ParamRow {
            key,
            value,
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn input(&self, field: Field) -> &Entity<TextInput> {
        if field == Field::Password && self.show_password {
            return &self.password_plain;
        }
        &self.inputs[field as usize]
    }

    pub(crate) fn text(&self, field: Field, cx: &App) -> String {
        let text = self.input(field).read(cx).text();
        if field.is_secret() || field == Field::StartupSql {
            text.to_string()
        } else {
            text.trim().to_string()
        }
    }

    pub(crate) fn set_text(&self, field: Field, text: impl Into<String>, cx: &mut App) {
        let text = text.into();
        if field == Field::Password {
            let plain = text.clone();
            self.password_plain
                .update(cx, |input, cx| input.set_text(plain, cx));
        }
        self.inputs[field as usize].update(cx, |input, cx| input.set_text(text, cx));
    }

    pub(crate) fn set_placeholder(
        &self,
        field: Field,
        text: impl Into<SharedString>,
        cx: &mut App,
    ) {
        let text = text.into();
        self.inputs[field as usize].update(cx, |input, cx| input.set_placeholder(text, cx));
    }

    pub(crate) fn error(&self, field: Field) -> Option<SharedString> {
        self.errors
            .iter()
            .find(|(candidate, _)| *candidate == field)
            .map(|(_, error)| error.clone())
    }

    fn field_changed(&mut self, field: Field, cx: &mut Context<Self>) {
        self.errors.retain(|(candidate, _)| *candidate != field);
        if self.pending.is_none() {
            self.result = None;
        }
        cx.notify();
    }

    pub(crate) fn toggle_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input(Field::Password).read(cx).text().to_string();
        let focused = self.input(Field::Password).read(cx).is_focused(window);
        self.show_password = !self.show_password;
        self.input(Field::Password)
            .update(cx, |input, cx| input.set_text(text, cx));
        if focused {
            self.focus_field(Field::Password, window, cx);
        }
        cx.notify();
    }

    pub(crate) fn focus_field(&self, field: Field, window: &mut Window, cx: &App) {
        self.input(field).read(cx).focus(window);
    }

    fn focus_initial(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let covered = self
            .workspace
            .upgrade()
            .is_some_and(|workspace| workspace.read(cx).has_active_modal());
        if covered {
            return;
        }
        let field = if self.selected.is_some()
            && self.form.auth.uses_secret()
            && self.card_fields().contains(&Field::Password)
        {
            Field::Password
        } else {
            Field::Name
        };
        self.focus_field(field, window, cx);
    }

    fn focus_order(&self) -> Vec<Entity<TextInput>> {
        if !self.advanced_open {
            let mut order = vec![self.search.clone()];
            order.extend(
                self.card_fields()
                    .into_iter()
                    .map(|field| self.input(field).clone()),
            );
            return order;
        }
        let mut order: Vec<Entity<TextInput>> = self
            .panel_fields()
            .into_iter()
            .map(|field| self.input(field).clone())
            .collect();
        if !self.collapsed.contains(&Section::Advanced) {
            for row in &self.params {
                order.push(row.key.clone());
                order.push(row.value.clone());
            }
        }
        order
    }

    fn step_focus(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let order = self.focus_order();
        let current = order
            .iter()
            .position(|input| input.read(cx).is_focused(window));
        if order.is_empty() {
            return;
        }
        let len = order.len() as isize;
        let next = match current {
            Some(ix) => (ix as isize + delta).rem_euclid(len) as usize,
            None if delta < 0 => order.len() - 1,
            None => 0,
        };
        order[next].read(cx).focus(window);
    }

    fn focus_next(&mut self, _: &FocusNextField, window: &mut Window, cx: &mut Context<Self>) {
        self.step_focus(1, window, cx);
    }

    fn focus_previous(
        &mut self,
        _: &FocusPreviousField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_focus(-1, window, cx);
    }

    fn focus_search(&mut self, _: &FocusSearch, window: &mut Window, cx: &mut Context<Self>) {
        self.search.read(cx).focus(window);
    }

    fn cancel(&mut self, _: &Cancel, window: &mut Window, cx: &mut Context<Self>) {
        if self.cancel_pending(cx) {
            return;
        }
        if self.advanced_open {
            self.close_advanced(window, cx);
        } else if !self.query.is_empty() {
            self.search.update(cx, |input, cx| input.clear(cx));
            self.search.read(cx).focus(window);
        } else if !self.errors.is_empty() || self.result.is_some() {
            self.errors.clear();
            self.result = None;
            cx.notify();
        } else if self.can_return {
            self.enter_workspace(window, cx);
        } else {
            cx.propagate();
        }
    }

    pub(crate) fn visible_sections(&self) -> Vec<Section> {
        Section::ALL
            .into_iter()
            .filter(|section| section.applies_to(self.form.driver))
            .collect()
    }

    pub(crate) fn toggle_section(&mut self, section: Section, cx: &mut Context<Self>) {
        if !self.collapsed.remove(&section) {
            self.collapsed.insert(section);
        }
        cx.notify();
    }

    pub(crate) fn reset_sections(&mut self) {
        self.collapsed = Section::ALL.into_iter().collect();
    }

    pub(crate) fn all_expanded(&self) -> bool {
        self.visible_sections()
            .iter()
            .all(|section| !self.collapsed.contains(section))
    }

    pub(crate) fn toggle_all_sections(&mut self, cx: &mut Context<Self>) {
        if !self.advanced_open {
            self.advanced_open = true;
            self.collapsed.clear();
        } else if self.all_expanded() {
            self.reset_sections();
        } else {
            self.collapsed.clear();
        }
        cx.notify();
    }

    pub(crate) fn reveal(&mut self, section: Section) {
        self.advanced_open = true;
        self.collapsed.remove(&section);
        if let Some(ix) = self
            .visible_sections()
            .iter()
            .position(|candidate| *candidate == section)
        {
            self.scroll.scroll_to_item(ix);
        }
    }

    pub(crate) fn reveal_field(&mut self, field: Field) {
        if field.in_card() {
            self.advanced_open = false;
        } else {
            self.reveal(field.section());
        }
    }

    pub(crate) fn open_advanced(&mut self, section: Option<Section>, cx: &mut Context<Self>) {
        match section {
            Some(section) => self.reveal(section),
            None => self.advanced_open = true,
        }
        cx.notify();
    }

    pub(crate) fn allow_return(&mut self) {
        self.can_return = true;
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) -> bool {
        self.sidebar_open = !self.sidebar_open;
        cx.notify();
        self.sidebar_open
    }

    pub(crate) fn sidebar_width(&self) -> Pixels {
        self.sidebar_width.unwrap_or(SIDEBAR_WIDTH)
    }

    fn resize_sidebar(
        &mut self,
        event: &DragMoveEvent<DraggedResize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.drag(cx).id.as_ref() != SIDEBAR_RESIZE_ID {
            return;
        }
        let width = event.event.position.x - event.bounds.left();
        self.sidebar_width = Some(width.clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH));
        cx.notify();
    }

    fn render_sidebar_handle(&self, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        ResizeHandle::vertical(SIDEBAR_RESIZE_ID)
            .on_reset(move |_, cx| {
                weak.update(cx, |this, cx| {
                    this.sidebar_width = None;
                    cx.notify();
                })
                .ok();
            })
            .into_any_element()
    }

    fn reserved_width(&self, cx: &App) -> Pixels {
        let sidebar = if self.sidebar_open {
            self.sidebar_width()
        } else {
            px(0.)
        };
        let dock = self
            .workspace
            .upgrade()
            .and_then(|workspace| workspace.read(cx).open_dock_width(DockPosition::Right, cx))
            .unwrap_or_default();
        sidebar + dock
    }

    pub(crate) fn close_advanced(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.advanced_open = false;
        self.focus_handle.focus(window);
        cx.notify();
    }
}

impl Render for ConnectScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        self.card_width = (window.viewport_size().width - self.reserved_width(cx) - CARD_GUTTER)
            .clamp(px(400.), CARD_WIDTH);
        let sidebar = self.sidebar_open.then(|| {
            [
                self.render_sidebar(cx).into_any_element(),
                self.render_sidebar_handle(cx),
            ]
        });
        self.card_top = ((window.viewport_size().height - CARD_HEIGHT) / 2.).max(px(32.));
        let root = h_flex()
            .key_context("ConnectScreen")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::focus_next))
            .on_action(cx.listener(Self::focus_previous))
            .on_action(cx.listener(Self::focus_search))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(|this, _: &Connect, window, cx| this.connect(window, cx)))
            .on_action(cx.listener(|this, _: &TestConnection, window, cx| this.test(window, cx)))
            .on_action(cx.listener(|this, _: &SaveConnection, window, cx| this.save(window, cx)))
            .on_action(
                cx.listener(|this, _: &NewConnection, window, cx| this.new_draft(window, cx)),
            )
            .on_action(cx.listener(
                |this, action: &actions::workspace::ActivateConnection, window, cx| {
                    this.connect_to(action.connection, None, window, cx)
                },
            ))
            .on_action(cx.listener(|this, _: &SelectNextConnection, window, cx| {
                this.select_relative(1, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &SelectPreviousConnection, window, cx| {
                    this.select_relative(-1, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &NextDriver, window, cx| this.cycle_driver(1, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &PreviousDriver, window, cx| {
                    this.cycle_driver(-1, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ToggleSections, _, cx| this.toggle_all_sections(cx)))
            .on_drag_move(cx.listener(Self::resize_sidebar))
            .relative()
            .size_full()
            .items_start()
            .bg(colors.editor)
            .font_ui(cx)
            .children(sidebar.into_iter().flatten())
            .child(self.render_main(cx))
            .children(self.render_panel(cx));
        guard::block_workspace_actions(root)
    }
}
