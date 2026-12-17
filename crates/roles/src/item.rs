use std::sync::Arc;

use domain::{ConnectionId, ResultSet};
use gpui::{EventEmitter, FocusHandle, Focusable, Task};
use session::{
    Session,
    db::{CancelToken, ExecuteOptions, StatementOutcome},
    roles::{
        ROLE_PARAMETERS, ROLES_QUERY, Role, drop_role_sql, mask_password, parse_roles, role_list,
        role_sql,
    },
};
use ui::{EmptyState, Spinner, Switch, prelude::*};
use workspace::{Item, ItemEvent, ItemState, ItemStatus, TabContent};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Field {
    Name,
    Limit,
    ValidUntil,
    Password,
    MemberOf,
    Members,
    SearchPath,
    StatementTimeout,
    WorkMem,
    SetRole,
    Comment,
}

const FIELDS: [Field; 11] = [
    Field::Name,
    Field::Limit,
    Field::ValidUntil,
    Field::Password,
    Field::MemberOf,
    Field::Members,
    Field::SearchPath,
    Field::StatementTimeout,
    Field::WorkMem,
    Field::SetRole,
    Field::Comment,
];

impl Field {
    fn placeholder(self) -> &'static str {
        match self {
            Field::Name => "role_name",
            Field::Limit => t("-1 for no limit"),
            Field::ValidUntil => t("Never expires"),
            Field::Password => t("Leave empty to keep the current password"),
            Field::MemberOf => "readers, writers",
            Field::Members => "alice, bob",
            Field::SearchPath => "\"$user\", public",
            Field::StatementTimeout => "30s",
            Field::WorkMem => "64MB",
            Field::SetRole => t("Role to switch to on login"),
            Field::Comment => t("What this role is for"),
        }
    }

    fn parameter(self) -> Option<&'static str> {
        match self {
            Field::SearchPath => Some(ROLE_PARAMETERS[0]),
            Field::StatementTimeout => Some(ROLE_PARAMETERS[1]),
            Field::WorkMem => Some(ROLE_PARAMETERS[2]),
            Field::SetRole => Some(ROLE_PARAMETERS[3]),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Flag {
    Login,
    Superuser,
    Inherit,
    CreateDb,
    CreateRole,
    Replication,
    BypassRls,
}

const FLAGS: [(Flag, &str); 7] = [
    (Flag::Login, "Can log in"),
    (Flag::Superuser, "Superuser"),
    (Flag::Inherit, "Inherits privileges"),
    (Flag::CreateDb, "Creates databases"),
    (Flag::CreateRole, "Creates roles"),
    (Flag::Replication, "Replication"),
    (Flag::BypassRls, "Bypasses row security"),
];

fn flag_mut(role: &mut Role, flag: Flag) -> &mut bool {
    match flag {
        Flag::Login => &mut role.login,
        Flag::Superuser => &mut role.superuser,
        Flag::Inherit => &mut role.inherit,
        Flag::CreateDb => &mut role.create_db,
        Flag::CreateRole => &mut role.create_role,
        Flag::Replication => &mut role.replication,
        Flag::BypassRls => &mut role.bypass_rls,
    }
}

pub struct RolesItem {
    connection: ConnectionId,
    roles: Vec<Role>,
    selected: Option<usize>,
    flags: Role,
    inputs: Vec<(Field, Entity<TextInput>)>,
    search: Entity<TextInput>,
    loading: bool,
    running: bool,
    confirm_drop: bool,
    error: Option<SharedString>,
    notice: Option<SharedString>,
    task: Option<Task<()>>,
    focus_handle: FocusHandle,
}

impl EventEmitter<ItemEvent> for RolesItem {}

impl Focusable for RolesItem {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn first_rows(outcomes: &[StatementOutcome]) -> Result<Arc<dyn ResultSet>, String> {
    if let Some(error) = outcomes.iter().find_map(|outcome| outcome.error()) {
        return Err(error.to_string());
    }
    outcomes
        .iter()
        .find_map(StatementOutcome::rows)
        .map(|rows| rows.clone() as Arc<dyn ResultSet>)
        .ok_or_else(|| String::from(t("The roles query returned nothing")))
}

impl RolesItem {
    pub fn key(connection: ConnectionId) -> SharedString {
        SharedString::from(format!("roles:{}", connection.0))
    }

    pub fn new(connection: ConnectionId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let inputs = FIELDS
            .into_iter()
            .map(|field| {
                let input = cx.new(|cx| {
                    let input = TextInput::new(cx)
                        .compact()
                        .placeholder(field.placeholder());
                    let input = if matches!(field, Field::Password) {
                        input.masked()
                    } else {
                        input
                    };
                    if matches!(field, Field::Name | Field::Comment | Field::Password) {
                        input
                    } else {
                        input.mono()
                    }
                });
                cx.subscribe_in(&input, window, |this, _, event: &TextInputEvent, _, cx| {
                    if *event == TextInputEvent::Changed {
                        this.error = None;
                        this.notice = None;
                        this.confirm_drop = false;
                        cx.notify();
                    }
                })
                .detach();
                (field, input)
            })
            .collect();
        let search = cx.new(|cx| {
            TextInput::new(cx)
                .compact()
                .icon(IconName::Search)
                .placeholder(t("Filter roles"))
        });
        cx.subscribe(&search, |_, _, _: &TextInputEvent, cx| cx.notify())
            .detach();
        let mut this = Self {
            connection,
            roles: Vec::new(),
            selected: None,
            flags: Role::default(),
            inputs,
            search,
            loading: false,
            running: false,
            confirm_drop: false,
            error: None,
            notice: None,
            task: None,
            focus_handle: cx.focus_handle(),
        };
        this.reload(None, cx);
        this
    }

    fn input(&self, field: Field) -> &Entity<TextInput> {
        &self
            .inputs
            .iter()
            .find(|(candidate, _)| *candidate == field)
            .expect("every field has an input")
            .1
    }

    fn text(&self, field: Field, cx: &App) -> String {
        self.input(field).read(cx).text().trim().to_string()
    }

    fn original(&self) -> Option<&Role> {
        self.selected.and_then(|ix| self.roles.get(ix))
    }

    fn draft(&self, cx: &App) -> Result<Role, String> {
        let limit = self.text(Field::Limit, cx);
        let connection_limit = if limit.is_empty() {
            -1
        } else {
            limit
                .parse()
                .map_err(|_| String::from(t("The connection limit must be a whole number")))?
        };
        let mut role = self.flags.clone();
        role.name = self.text(Field::Name, cx);
        role.connection_limit = connection_limit;
        role.valid_until = self.text(Field::ValidUntil, cx);
        role.member_of = role_list(&self.text(Field::MemberOf, cx));
        role.members = role_list(&self.text(Field::Members, cx));
        role.comment = self.text(Field::Comment, cx);
        role.parameters = FIELDS
            .into_iter()
            .filter_map(|field| {
                let name = field.parameter()?;
                let value = self.text(field, cx);
                (!value.is_empty()).then(|| (name.to_string(), value))
            })
            .collect();
        Ok(role)
    }

    fn statements(&self, cx: &App) -> Result<Vec<String>, String> {
        let draft = self.draft(cx)?;
        let password = self.input(Field::Password).read(cx).text().to_string();
        role_sql(self.original(), &draft, &password)
    }

    fn load_form(&mut self, role: &Role, cx: &mut Context<Self>) {
        self.flags = role.clone();
        let values = [
            (Field::Name, role.name.clone()),
            (
                Field::Limit,
                if role.connection_limit == -1 {
                    String::new()
                } else {
                    role.connection_limit.to_string()
                },
            ),
            (Field::ValidUntil, role.valid_until.clone()),
            (Field::Password, String::new()),
            (Field::MemberOf, role.member_of.join(", ")),
            (Field::Members, role.members.join(", ")),
            (Field::Comment, role.comment.clone()),
        ];
        for (field, value) in values {
            self.input(field)
                .update(cx, |input, cx| input.set_text(value, cx));
        }
        for field in FIELDS {
            if let Some(name) = field.parameter() {
                let value = role.parameter(name).to_string();
                self.input(field)
                    .update(cx, |input, cx| input.set_text(value, cx));
            }
        }
        self.error = None;
        self.confirm_drop = false;
    }

    fn select(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        self.selected = ix;
        self.notice = None;
        let role = ix
            .and_then(|ix| self.roles.get(ix).cloned())
            .unwrap_or_default();
        self.load_form(&role, cx);
        cx.notify();
    }

    fn reload(&mut self, select: Option<String>, cx: &mut Context<Self>) {
        self.loading = true;
        cx.notify();
        let connection = self.connection;
        let task = Session::global(cx).update(cx, |session, cx| {
            session.execute_untracked(
                connection,
                ROLES_QUERY,
                ExecuteOptions::default(),
                CancelToken::new(),
                cx,
            )
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = task
                .await
                .map_err(|error| error.to_string())
                .and_then(|outcomes| first_rows(&outcomes));
            this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok(rows) => {
                        this.roles = parse_roles(rows.as_ref());
                        let name = select.or_else(|| this.original().map(|role| role.name.clone()));
                        let ix = name
                            .and_then(|name| this.roles.iter().position(|role| role.name == name));
                        let ix = ix.or_else(|| (!this.roles.is_empty()).then_some(0));
                        let notice = this.notice.take();
                        this.select(ix, cx);
                        this.notice = notice;
                    }
                    Err(error) => this.error = Some(error.into()),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn run(
        &mut self,
        statements: Vec<String>,
        select: Option<String>,
        done: &'static str,
        cx: &mut Context<Self>,
    ) {
        if statements.is_empty() || self.running {
            return;
        }
        self.running = true;
        self.error = None;
        cx.notify();
        let connection = self.connection;
        let task = Session::global(cx).update(cx, |session, cx| {
            session.execute_untracked(
                connection,
                statements.join("\n"),
                ExecuteOptions::default(),
                CancelToken::new(),
                cx,
            )
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let failure = match task.await {
                Ok(outcomes) => outcomes
                    .iter()
                    .find_map(|outcome| outcome.error().map(ToString::to_string)),
                Err(error) => Some(error.to_string()),
            };
            this.update(cx, |this, cx| {
                this.running = false;
                match failure {
                    Some(error) => this.error = Some(error.into()),
                    None => {
                        this.notice = Some(done.into());
                        this.reload(select, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        match self.statements(cx) {
            Ok(statements) => {
                let name = self.text(Field::Name, cx);
                let done = if self.selected.is_some() {
                    t("Role updated")
                } else {
                    t("Role created")
                };
                self.run(statements, Some(name), done, cx);
            }
            Err(error) => {
                self.error = Some(error.into());
                cx.notify();
            }
        }
    }

    fn drop_role(&mut self, cx: &mut Context<Self>) {
        let Some(role) = self.original().cloned() else {
            return;
        };
        if !self.confirm_drop {
            self.confirm_drop = true;
            cx.notify();
            return;
        }
        self.confirm_drop = false;
        self.selected = None;
        self.run(vec![drop_role_sql(&role.name)], None, t("Role dropped"), cx);
    }

    fn toggle_flag(&mut self, flag: Flag, cx: &mut Context<Self>) {
        let value = flag_mut(&mut self.flags, flag);
        *value = !*value;
        self.error = None;
        self.confirm_drop = false;
        cx.notify();
    }

    fn connection_name(&self, cx: &App) -> SharedString {
        Session::global(cx)
            .read(cx)
            .connection(self.connection)
            .map(|connection| SharedString::from(connection.name.to_string()))
            .unwrap_or_default()
    }

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let query = self.search.read(cx).text().trim().to_lowercase();
        let rows = self
            .roles
            .iter()
            .enumerate()
            .filter(|(_, role)| query.is_empty() || role.name.to_lowercase().contains(&query))
            .map(|(ix, role)| {
                let selected = self.selected == Some(ix);
                h_flex()
                    .id(("role-row", ix))
                    .w_full()
                    .h(rems_from_px(30.))
                    .px_2()
                    .gap_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(selected, |this| this.bg(colors.element_selected))
                    .when(!selected, |this| {
                        this.hover(|this| this.bg(colors.element_hover))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.select(Some(ix), cx)))
                    .child(
                        Icon::new(if role.login {
                            IconName::User
                        } else {
                            IconName::Users
                        })
                        .size(IconSize::XSmall)
                        .color(Color::Muted),
                    )
                    .child(
                        Label::new(role.name.clone())
                            .size(LabelSize::Small)
                            .truncate(),
                    )
                    .child(div().flex_1())
                    .when(role.superuser, |this| {
                        this.child(
                            Label::new("super")
                                .size(LabelSize::XSmall)
                                .color(Color::Warning),
                        )
                    })
            });
        v_flex()
            .w(rems_from_px(260.))
            .flex_none()
            .h_full()
            .border_r_1()
            .border_color(colors.border_variant)
            .child(
                v_flex().p_2().gap_2().child(self.search.clone()).child(
                    Button::new("roles-new", t("New role"))
                        .icon(IconName::Plus)
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Outlined)
                        .full_width()
                        .on_click(cx.listener(|this, _, _, cx| this.select(None, cx))),
                ),
            )
            .child(
                v_flex()
                    .id("roles-list")
                    .flex_1()
                    .min_h_0()
                    .px_2()
                    .pb_2()
                    .overflow_y_scroll()
                    .children(rows),
            )
    }

    fn field_row(&self, label: &'static str, field: Field) -> impl IntoElement + use<> {
        v_flex()
            .gap_1()
            .min_w(rems_from_px(220.))
            .flex_1()
            .child(
                Label::new(label)
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
            )
            .child(self.input(field).clone())
    }

    fn section(title: &'static str) -> impl IntoElement {
        Label::new(title)
            .size(LabelSize::Small)
            .medium()
            .color(Color::Muted)
    }

    fn render_form(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let creating = self.selected.is_none();
        let preview = self.statements(cx);
        let password = self.input(Field::Password).read(cx).text().to_string();
        let (sql, problem) = match &preview {
            Ok(statements) => (
                statements
                    .iter()
                    .map(|statement| mask_password(statement, &password))
                    .collect::<Vec<_>>(),
                None,
            ),
            Err(error) => (Vec::new(), Some(SharedString::from(error.clone()))),
        };
        let error = self.error.clone().or(problem);
        let can_apply = !sql.is_empty() && !self.running && preview.is_ok();
        let switches = FLAGS.into_iter().map(|(flag, label)| {
            let mut role = self.flags.clone();
            let on = *flag_mut(&mut role, flag);
            Switch::new(SharedString::from(format!("role-flag-{label}")), on)
                .label(t(label))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_flag(flag, cx)))
        });
        let title = if creating {
            SharedString::from(t("New role"))
        } else {
            SharedString::from(
                self.original()
                    .map(|role| role.name.clone())
                    .unwrap_or_default(),
            )
        };
        v_flex()
            .id("role-form")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .p_4()
            .gap_4()
            .child(
                h_flex()
                    .gap_2()
                    .child(Label::new(title).size(LabelSize::Large).medium())
                    .child(div().flex_1())
                    .when(!creating, |this| {
                        this.child(
                            Button::new(
                                "role-drop",
                                if self.confirm_drop {
                                    t("Click again to drop")
                                } else {
                                    t("Drop role")
                                },
                            )
                            .icon(IconName::Trash)
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Ghost)
                            .disabled(self.running)
                            .on_click(cx.listener(|this, _, _, cx| this.drop_role(cx))),
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap_3()
                    .flex_wrap()
                    .child(self.field_row(t("Name"), Field::Name))
                    .child(self.field_row(t("Password"), Field::Password)),
            )
            .child(Self::section(t("Privileges")))
            .child(h_flex().gap_x_5().gap_y_2().flex_wrap().children(switches))
            .child(
                h_flex()
                    .gap_3()
                    .flex_wrap()
                    .child(self.field_row(t("Connection limit"), Field::Limit))
                    .child(self.field_row(t("Valid until"), Field::ValidUntil)),
            )
            .child(Self::section(t("Membership")))
            .child(
                h_flex()
                    .gap_3()
                    .flex_wrap()
                    .child(self.field_row(t("Member of"), Field::MemberOf))
                    .child(self.field_row(t("Members"), Field::Members)),
            )
            .child(Self::section(t("Session defaults")))
            .child(
                h_flex()
                    .gap_3()
                    .flex_wrap()
                    .child(self.field_row("search_path", Field::SearchPath))
                    .child(self.field_row("statement_timeout", Field::StatementTimeout))
                    .child(self.field_row("work_mem", Field::WorkMem))
                    .child(self.field_row("role", Field::SetRole)),
            )
            .child(h_flex().child(self.field_row(t("Comment"), Field::Comment)))
            .child(
                v_flex()
                    .w_full()
                    .p_2()
                    .gap_0p5()
                    .rounded_md()
                    .border_1()
                    .border_color(colors.border_variant)
                    .bg(colors.editor)
                    .map(|this| {
                        if sql.is_empty() {
                            this.child(
                                Label::new(t("No changes"))
                                    .size(LabelSize::Small)
                                    .color(Color::Placeholder),
                            )
                        } else {
                            this.children(
                                sql.iter().map(|line| {
                                    Label::new(line.clone()).size(LabelSize::Small).mono()
                                }),
                            )
                        }
                    }),
            )
            .child(
                h_flex()
                    .gap_2()
                    .children(error.map(|error| {
                        Label::new(error)
                            .size(LabelSize::Small)
                            .color(Color::Danger)
                    }))
                    .children(self.notice.clone().map(|notice| {
                        Label::new(notice)
                            .size(LabelSize::Small)
                            .color(Color::Success)
                    }))
                    .child(div().flex_1())
                    .when(!creating, |this| {
                        this.child(
                            Button::new("role-revert", t("Revert"))
                                .size(ButtonSize::Compact)
                                .style(ButtonStyle::Ghost)
                                .disabled(self.running)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let selected = this.selected;
                                    this.select(selected, cx)
                                })),
                        )
                    })
                    .child(
                        Button::new(
                            "role-apply",
                            match (self.running, creating) {
                                (true, _) => t("Applying…"),
                                (false, true) => t("Create role"),
                                (false, false) => t("Apply changes"),
                            },
                        )
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Filled)
                        .disabled(!can_apply)
                        .on_click(cx.listener(|this, _, _, cx| this.apply(cx))),
                    ),
            )
    }
}

impl Render for RolesItem {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let body = if self.loading && self.roles.is_empty() {
            h_flex()
                .size_full()
                .justify_center()
                .items_center()
                .gap_2()
                .child(Spinner::new().id("roles-loading").size(IconSize::Small))
                .child(Label::new(t("Loading roles…")).color(Color::Muted))
                .into_any_element()
        } else if self.roles.is_empty() && self.error.is_some() {
            div()
                .p_6()
                .child(EmptyState::new(
                    IconName::AlertTriangle,
                    t("Couldn't read the roles"),
                    self.error.clone().unwrap_or_default(),
                ))
                .into_any_element()
        } else {
            h_flex()
                .size_full()
                .items_start()
                .child(self.render_list(cx))
                .child(self.render_form(cx))
                .into_any_element()
        };
        div()
            .id("roles")
            .key_context("Roles")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(colors.background)
            .child(body)
    }
}

impl Item for RolesItem {
    fn tab_content(&self, cx: &App) -> TabContent {
        TabContent::new(tf("{} · roles", &[&self.connection_name(cx)]))
            .icon(IconName::Users, Color::Accent)
    }

    fn dedup_key(&self, _cx: &App) -> Option<SharedString> {
        Some(Self::key(self.connection))
    }

    fn connection(&self, _cx: &App) -> Option<ConnectionId> {
        Some(self.connection)
    }

    fn status(&self, _cx: &App) -> ItemStatus {
        ItemStatus {
            language: Some(SharedString::from(t("Roles"))),
            rows: Some(self.roles.len()),
            state: self.running.then(|| ItemState::busy(t("Applying…"))),
            ..ItemStatus::default()
        }
    }
}
