use std::path::PathBuf;

use domain::{ConnectionId, ConnectionStatus, DriverKind, Environment};
use gpui::{EventEmitter, FocusHandle, Focusable, Task};
use session::{
    Session,
    db::{
        CancelToken, ExecuteOptions,
        tools::{
            DumpFormat, DumpScope, RestoreOptions, dump_command, dump_tools, find_program,
            private_output, restore_command, restore_tools, tool_version,
        },
    },
    string_literal,
};
use ui::{EmptyState, SegmentedControl, Spinner, Switch, prelude::*};
use workspace::{Item, ItemEvent, ItemState, ItemStatus, TabContent};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Backup,
    Restore,
}

#[derive(Clone, PartialEq, Debug)]
enum Phase {
    Idle,
    Running(SharedString),
    Done(SharedString),
    Failed(SharedString),
}

#[derive(Clone, PartialEq, Debug)]
enum Tool {
    Checking,
    Builtin,
    Found(PathBuf, Option<SharedString>),
    Missing(&'static str),
    Unsupported,
}

pub struct BackupItem {
    mode: Mode,
    connection: Option<ConnectionId>,
    format: DumpFormat,
    scope: DumpScope,
    restore: RestoreOptions,
    archive: Option<PathBuf>,
    tool: Tool,
    phase: Phase,
    log: SharedString,
    confirm_restore: bool,
    cancel: CancelToken,
    task: Option<Task<()>>,
    tool_task: Option<Task<()>>,
    focus_handle: FocusHandle,
}

impl EventEmitter<ItemEvent> for BackupItem {}

impl Focusable for BackupItem {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn can_back_up(driver: DriverKind) -> bool {
    driver == DriverKind::Sqlite || !dump_tools(driver).is_empty()
}

fn can_restore(driver: DriverKind) -> bool {
    !restore_tools(driver).is_empty()
}

fn file_stem(name: &str) -> String {
    let mut stem = String::new();
    for ch in name.chars() {
        if ch.is_alphanumeric() {
            stem.extend(ch.to_lowercase());
        } else if !stem.ends_with('-') && !stem.is_empty() {
            stem.push('-');
        }
    }
    let stem = stem.trim_end_matches('-');
    if stem.is_empty() {
        String::from("backup")
    } else {
        stem.to_string()
    }
}

fn save_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let downloads = home.join("Downloads");
    if downloads.is_dir() { downloads } else { home }
}

fn written(path: &std::path::Path) -> String {
    let size = std::fs::metadata(path).map_or(0, |meta| meta.len());
    tf(
        "Backup written to {} ({})",
        &[&path.display(), &session::db::pretty_size(size)],
    )
}

impl BackupItem {
    pub fn new(connection: Option<ConnectionId>, cx: &mut Context<Self>) -> Self {
        let connection = connection.filter(|id| {
            Self::connections(Mode::Backup, cx)
                .iter()
                .any(|(known, _, _)| known == id)
        });
        let mut this = Self {
            mode: Mode::Backup,
            connection,
            format: DumpFormat::Archive,
            scope: DumpScope::Everything,
            restore: RestoreOptions::default(),
            archive: None,
            tool: Tool::Checking,
            phase: Phase::Idle,
            log: SharedString::default(),
            confirm_restore: false,
            cancel: CancelToken::new(),
            task: None,
            tool_task: None,
            focus_handle: cx.focus_handle(),
        };
        this.check_tool(cx);
        this
    }

    fn connections(mode: Mode, cx: &App) -> Vec<(ConnectionId, SharedString, DriverKind)> {
        Session::global(cx)
            .read(cx)
            .connections()
            .iter()
            .filter(|connection| !connection.demo)
            .filter(|connection| match mode {
                Mode::Backup => can_back_up(connection.driver),
                Mode::Restore => can_restore(connection.driver),
            })
            .map(|connection| {
                (
                    connection.id,
                    SharedString::from(connection.name.to_string()),
                    connection.driver,
                )
            })
            .collect()
    }

    fn driver(&self, cx: &App) -> Option<DriverKind> {
        Session::global(cx)
            .read(cx)
            .connection(self.connection?)
            .map(|connection| connection.driver)
    }

    fn connection_name(&self, cx: &App) -> Option<SharedString> {
        Session::global(cx)
            .read(cx)
            .connection(self.connection?)
            .map(|connection| SharedString::from(connection.name.to_string()))
    }

    fn guard(&self, cx: &App) -> (bool, bool) {
        self.connection
            .and_then(|id| Session::global(cx).read(cx).connection(id))
            .map_or((false, false), |connection| {
                (
                    connection.read_only,
                    connection.environment == Environment::Production,
                )
            })
    }

    fn is_running(&self) -> bool {
        matches!(self.phase, Phase::Running(_))
    }

    fn check_tool(&mut self, cx: &mut Context<Self>) {
        self.tool_task = None;
        let Some(driver) = self.driver(cx) else {
            self.tool = Tool::Unsupported;
            cx.notify();
            return;
        };
        let names = match self.mode {
            Mode::Backup if driver == DriverKind::Sqlite => {
                self.tool = Tool::Builtin;
                cx.notify();
                return;
            }
            Mode::Backup => dump_tools(driver),
            Mode::Restore => restore_tools(driver),
        };
        let Some(first) = names.first().copied() else {
            self.tool = Tool::Unsupported;
            cx.notify();
            return;
        };
        let Some(program) = find_program(names) else {
            self.tool = Tool::Missing(first);
            cx.notify();
            return;
        };
        self.tool = Tool::Found(program.clone(), None);
        let version = runtime::spawn_result(tool_version(program.clone()));
        self.tool_task = Some(cx.spawn(async move |this, cx| {
            let version = version.await.ok().flatten();
            this.update(cx, |this, cx| {
                if matches!(&this.tool, Tool::Found(found, _) if *found == program) {
                    this.tool = Tool::Found(program, version.map(SharedString::from));
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if self.is_running() || self.mode == mode {
            return;
        }
        self.mode = mode;
        self.phase = Phase::Idle;
        self.confirm_restore = false;
        self.log = SharedString::default();
        let allowed = Self::connections(mode, cx);
        if !allowed
            .iter()
            .any(|(id, _, _)| Some(*id) == self.connection)
        {
            self.connection = None;
        }
        self.check_tool(cx);
        cx.emit(ItemEvent::UpdateTab);
    }

    fn set_connection(&mut self, id: ConnectionId, cx: &mut Context<Self>) {
        self.connection = Some(id);
        self.phase = Phase::Idle;
        self.confirm_restore = false;
        self.check_tool(cx);
        cx.emit(ItemEvent::UpdateTab);
    }

    fn fail(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.phase = Phase::Failed(message.into());
        self.confirm_restore = false;
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.cancel.cancel();
        self.task = None;
        self.fail(t("Cancelled"), cx);
    }

    fn begin(&mut self, label: &'static str, cx: &mut Context<Self>) -> CancelToken {
        self.cancel.cancel();
        self.cancel = CancelToken::new();
        self.phase = Phase::Running(label.into());
        self.log = SharedString::default();
        self.confirm_restore = false;
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
        self.cancel.clone()
    }

    fn finish(&mut self, result: Result<(String, String), String>, cx: &mut Context<Self>) {
        if !self.is_running() {
            return;
        }
        match result {
            Ok((summary, log)) => {
                self.phase = Phase::Done(summary.into());
                self.log = log.into();
            }
            Err(error) => {
                let headline = error
                    .lines()
                    .rev()
                    .find(|line| !line.trim().is_empty())
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                self.phase = Phase::Failed(headline.into());
                self.log = error.into();
            }
        }
        cx.emit(ItemEvent::UpdateTab);
        cx.notify();
    }

    fn start_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(connection), Some(driver)) = (self.connection, self.driver(cx)) else {
            return self.fail(t("Choose the connection to back up"), cx);
        };
        let extension = match (driver, self.format) {
            (DriverKind::Sqlite, _) => "sqlite",
            (DriverKind::Postgres, DumpFormat::Archive) => "dump",
            _ => "sql",
        };
        let program = match &self.tool {
            Tool::Found(program, _) => Some(program.clone()),
            Tool::Builtin => None,
            Tool::Missing(name) => {
                return self.fail(
                    tf(
                        "{} is not installed, so Cryo can't make this backup.",
                        &[name],
                    ),
                    cx,
                );
            }
            Tool::Checking | Tool::Unsupported => return,
        };
        let stem = file_stem(&self.connection_name(cx).unwrap_or_default());
        let picked = cx.prompt_for_new_path(&save_dir(), Some(&format!("{stem}.{extension}")));
        let (format, scope) = (self.format, self.scope);
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let Ok(cancel) = this.update(cx, |this, cx| this.begin(t("Backing up…"), cx)) else {
                return;
            };
            let target = path.clone();
            let run = match program {
                Some(program) => this.update(cx, |_, cx| {
                    let task = Session::global(cx).update(cx, |session, cx| {
                        session.run_tool(
                            connection,
                            move |tool| {
                                private_output(&target)?;
                                dump_command(tool, program, format, scope, &target)
                            },
                            cancel,
                            cx,
                        )
                    });
                    cx.background_spawn(
                        async move { task.await.map_err(|error| error.to_string()) },
                    )
                }),
                None => this.update(cx, |_, cx| sqlite_backup(connection, target, cx)),
            };
            let Ok(run) = run else {
                return;
            };
            let result = run.await.map(|log| (written(&path), log));
            this.update(cx, |this, cx| this.finish(result, cx)).ok();
        }));
    }

    fn pick_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(SharedString::from(t("Choose"))),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            this.update(cx, |this, cx| {
                this.archive = paths.into_iter().next();
                this.phase = Phase::Idle;
                this.confirm_restore = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn start_restore(&mut self, cx: &mut Context<Self>) {
        let Some(connection) = self.connection else {
            return self.fail(t("Choose the connection to restore into"), cx);
        };
        let Some(archive) = self.archive.clone() else {
            return self.fail(t("Choose the backup archive to restore"), cx);
        };
        let (read_only, _) = self.guard(cx);
        if read_only {
            return self.fail(
                t("This connection is read-only, so nothing was restored."),
                cx,
            );
        }
        let program = match &self.tool {
            Tool::Found(program, _) => program.clone(),
            Tool::Missing(name) => {
                return self.fail(
                    tf(
                        "{} is not installed, so Cryo can't restore this archive.",
                        &[name],
                    ),
                    cx,
                );
            }
            _ => return,
        };
        if !self.confirm_restore {
            self.confirm_restore = true;
            self.phase = Phase::Idle;
            cx.notify();
            return;
        }
        let options = self.restore;
        let cancel = self.begin(t("Restoring…"), cx);
        let run = Session::global(cx).update(cx, |session, cx| {
            session.run_tool(
                connection,
                move |tool| restore_command(tool, program, options, &archive),
                cancel,
                cx,
            )
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = run
                .await
                .map(|log| (String::from(t("Restore finished")), log))
                .map_err(|error| error.to_string());
            this.update(cx, |this, cx| {
                this.finish(result, cx);
                Session::global(cx)
                    .update(cx, |session, cx| session.refresh_catalog(connection, cx))
                    .detach();
            })
            .ok();
        }));
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_running() {
            return;
        }
        match self.mode {
            Mode::Backup => self.start_backup(window, cx),
            Mode::Restore => self.start_restore(cx),
        }
    }

    fn connection_select(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let weak = cx.entity().downgrade();
        let label = self
            .connection_name(cx)
            .unwrap_or_else(|| SharedString::from(t("Choose connection")));
        let current = self.connection;
        let options = Self::connections(self.mode, cx)
            .into_iter()
            .map(|(id, name, driver)| {
                let weak = weak.clone();
                SelectOption::new(name)
                    .detail(driver.info().name)
                    .selected(current == Some(id))
                    .on_select(move |_, cx| {
                        weak.update(cx, |this, cx| this.set_connection(id, cx)).ok();
                    })
            });
        Select::new("backup-connection", label)
            .icon(IconName::Database)
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Outlined)
            .placeholder(current.is_none())
            .disabled(self.is_running())
            .options(options)
    }

    fn switch(
        &self,
        id: &'static str,
        label: &'static str,
        on: bool,
        toggle: fn(&mut Self),
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        Switch::new(id, on)
            .label(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.is_running() {
                    toggle(this);
                    this.confirm_restore = false;
                    cx.notify();
                }
            }))
    }

    fn tool_line(&self) -> (String, Color) {
        match &self.tool {
            Tool::Checking => (String::new(), Color::Muted),
            Tool::Builtin => (
                String::from(t("Cryo copies the database itself, no extra tool needed.")),
                Color::Muted,
            ),
            Tool::Found(program, version) => (
                match version {
                    Some(version) => format!("{version} · {}", program.display()),
                    None => program.display().to_string(),
                },
                Color::Muted,
            ),
            Tool::Missing(name) => (
                tf(
                    "{} was not found. Install the database's client tools and reopen this tab.",
                    &[name],
                ),
                Color::Danger,
            ),
            Tool::Unsupported => (
                String::from(t(
                    "Choose a PostgreSQL, MySQL, MariaDB or SQLite connection.",
                )),
                Color::Muted,
            ),
        }
    }

    fn render_options(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let driver = self.driver(cx);
        let (read_only, production) = self.guard(cx);
        let row = |label: &'static str, content: AnyElement| {
            h_flex()
                .w_full()
                .min_h(rems_from_px(32.))
                .gap_2()
                .child(
                    div()
                        .w(rems_from_px(120.))
                        .flex_none()
                        .child(Label::new(label).size(LabelSize::Small).color(Color::Muted)),
                )
                .child(content)
                .into_any_element()
        };
        let mut rows = vec![row(
            t("Connection"),
            h_flex()
                .gap_2()
                .child(self.connection_select(cx))
                .when(production && self.mode == Mode::Restore, |this| {
                    this.child(
                        Label::new(t("Production · writes go to a production database"))
                            .size(LabelSize::XSmall)
                            .color(Color::Danger),
                    )
                })
                .when(read_only && self.mode == Mode::Restore, |this| {
                    this.child(
                        Label::new(t("Read-only connection"))
                            .size(LabelSize::XSmall)
                            .color(Color::Warning),
                    )
                })
                .into_any_element(),
        )];
        let (tool, tool_color) = self.tool_line();
        rows.push(row(
            t("Tool"),
            Label::new(tool)
                .size(LabelSize::Small)
                .color(tool_color)
                .truncate()
                .into_any_element(),
        ));
        match self.mode {
            Mode::Backup => {
                if driver == Some(DriverKind::Postgres) {
                    let weak = cx.entity().downgrade();
                    rows.push(row(
                        t("Format"),
                        SegmentedControl::new("backup-format")
                            .size(ButtonSize::Compact)
                            .selected(usize::from(self.format == DumpFormat::Sql))
                            .option(t("Archive, restorable from Cryo"), None)
                            .option(t("Plain SQL"), None)
                            .on_select(move |index, _, cx| {
                                weak.update(cx, |this, cx| {
                                    if !this.is_running() {
                                        this.format = if index == 0 {
                                            DumpFormat::Archive
                                        } else {
                                            DumpFormat::Sql
                                        };
                                        cx.notify();
                                    }
                                })
                                .ok();
                            })
                            .into_any_element(),
                    ));
                }
                if driver.is_some_and(|driver| driver != DriverKind::Sqlite) {
                    let weak = cx.entity().downgrade();
                    let scopes = [
                        DumpScope::Everything,
                        DumpScope::SchemaOnly,
                        DumpScope::DataOnly,
                    ];
                    rows.push(row(
                        t("Include"),
                        SegmentedControl::new("backup-scope")
                            .size(ButtonSize::Compact)
                            .selected(
                                scopes
                                    .iter()
                                    .position(|scope| *scope == self.scope)
                                    .unwrap_or(0),
                            )
                            .option(t("Structure and data"), None)
                            .option(t("Structure only"), None)
                            .option(t("Data only"), None)
                            .on_select(move |index, _, cx| {
                                weak.update(cx, |this, cx| {
                                    if let Some(scope) = scopes.get(index).copied()
                                        && !this.is_running()
                                    {
                                        this.scope = scope;
                                        cx.notify();
                                    }
                                })
                                .ok();
                            })
                            .into_any_element(),
                    ));
                }
            }
            Mode::Restore => {
                let file = self.archive.as_ref().map(|path| path.display().to_string());
                rows.push(row(
                    t("Archive"),
                    h_flex()
                        .gap_2()
                        .min_w_0()
                        .child(
                            Button::new("backup-archive", t("Choose file…"))
                                .icon(IconName::FolderOpen)
                                .size(ButtonSize::Compact)
                                .style(ButtonStyle::Outlined)
                                .disabled(self.is_running())
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.pick_archive(window, cx)
                                    }),
                                ),
                        )
                        .child(
                            Label::new(file.unwrap_or_else(|| String::from(t("No file chosen"))))
                                .size(LabelSize::Small)
                                .mono()
                                .color(Color::Muted)
                                .truncate(),
                        )
                        .into_any_element(),
                ));
                rows.push(row(
                    t("Options"),
                    h_flex()
                        .gap_4()
                        .flex_wrap()
                        .child(self.switch(
                            "backup-clean",
                            t("Drop the objects it replaces first"),
                            self.restore.clean,
                            |this| this.restore.clean = !this.restore.clean,
                            cx,
                        ))
                        .child(self.switch(
                            "backup-owners",
                            t("Keep owners and privileges"),
                            self.restore.keep_owners,
                            |this| this.restore.keep_owners = !this.restore.keep_owners,
                            cx,
                        ))
                        .into_any_element(),
                ));
            }
        }
        v_flex().w_full().gap_1().children(rows)
    }

    fn render_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        if self.log.is_empty() {
            let (title, body) = match self.mode {
                Mode::Backup => (
                    t("Back up a database"),
                    t(
                        "Cryo runs the engine's own backup tool with this connection's settings and writes one file where you choose. The password never appears in the command line.",
                    ),
                ),
                Mode::Restore => (
                    t("Restore a PostgreSQL archive"),
                    t(
                        "Restores an archive made by Cryo or pg_dump in one transaction: if anything fails, the database stays as it was. Plain .sql files are run from Transfer › Import SQL file.",
                    ),
                ),
            };
            return div()
                .flex_1()
                .p_6()
                .child(EmptyState::new(IconName::HardDrive, title, body))
                .into_any_element();
        }
        div()
            .id("backup-log")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_4()
            .child(
                div()
                    .w_full()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(colors.border_variant)
                    .bg(colors.editor)
                    .child(Label::new(self.log.clone()).size(LabelSize::Small).mono()),
            )
            .into_any_element()
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let running = self.is_running();
        let (message, color) = match &self.phase {
            Phase::Idle if self.confirm_restore => (
                Some(SharedString::from(t(
                    "Restoring changes this database. Click again to go ahead.",
                ))),
                Color::Warning,
            ),
            Phase::Idle => (None, Color::Muted),
            Phase::Running(label) => (Some(label.clone()), Color::Muted),
            Phase::Done(label) => (Some(label.clone()), Color::Success),
            Phase::Failed(label) => (Some(label.clone()), Color::Danger),
        };
        let ready = matches!(self.tool, Tool::Found(..) | Tool::Builtin);
        let label = match (self.mode, self.confirm_restore) {
            (Mode::Backup, _) => t("Back up…"),
            (Mode::Restore, false) => t("Restore"),
            (Mode::Restore, true) => t("Restore now"),
        };
        h_flex()
            .w_full()
            .flex_none()
            .h(rems_from_px(44.))
            .px_4()
            .gap_2()
            .border_t_1()
            .border_color(colors.border_variant)
            .bg(ui::chrome_background(cx))
            .when(running, |this| {
                this.child(Spinner::new().id("backup-spinner").size(IconSize::Small))
            })
            .child(div().flex_1().min_w_0().children(message.map(|message| {
                Label::new(message)
                    .size(LabelSize::Small)
                    .color(color)
                    .truncate()
            })))
            .child(if running {
                Button::new("backup-cancel", t("Cancel"))
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Ghost)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
                    .into_any_element()
            } else {
                Button::new("backup-start", label)
                    .icon(match self.mode {
                        Mode::Backup => IconName::Download,
                        Mode::Restore => IconName::Upload,
                    })
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Filled)
                    .disabled(!ready)
                    .on_click(cx.listener(|this, _, window, cx| this.start(window, cx)))
                    .into_any_element()
            })
    }
}

fn sqlite_backup(
    connection: ConnectionId,
    target: PathBuf,
    cx: &mut Context<BackupItem>,
) -> Task<Result<String, String>> {
    let session = Session::global(cx);
    let connected = session
        .read(cx)
        .connection(connection)
        .is_some_and(|found| found.status == ConnectionStatus::Connected);
    let connect = (!connected)
        .then(|| session.update(cx, |session, cx| session.connect(connection, None, cx)));
    let weak = session.downgrade();
    cx.spawn(async move |_, cx| {
        if let Some(connect) = connect {
            connect.await.map_err(|error| error.to_string())?;
        }
        let file = target.clone();
        cx.background_executor()
            .spawn(async move {
                match std::fs::remove_file(&file) {
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                        Err(error.to_string())
                    }
                    _ => Ok(()),
                }
            })
            .await?;
        let Some(path) = target.to_str() else {
            return Err(String::from(t(
                "Choose a file name without unusual characters",
            )));
        };
        let sql = format!("VACUUM INTO {}", string_literal(DriverKind::Sqlite, path));
        let run = weak
            .update(cx, |session, cx| {
                session.execute_untracked(
                    connection,
                    sql,
                    ExecuteOptions::default(),
                    CancelToken::new(),
                    cx,
                )
            })
            .map_err(|_| String::from(t("Cryo closed the backup")))?;
        let outcomes = run.await.map_err(|error| error.to_string())?;
        match outcomes.iter().find_map(|outcome| outcome.error()) {
            Some(error) => Err(error.to_string()),
            None => Ok(String::new()),
        }
    })
}

impl Render for BackupItem {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let modes = SegmentedControl::new("backup-modes")
            .size(ButtonSize::Compact)
            .selected(usize::from(self.mode == Mode::Restore))
            .option(t("Back up"), None)
            .option(t("Restore"), None)
            .on_select(move |index, _, cx| {
                let mode = if index == 0 {
                    Mode::Backup
                } else {
                    Mode::Restore
                };
                weak.update(cx, |this, cx| this.set_mode(mode, cx)).ok();
            });
        let options = self.render_options(cx);
        let body = self.render_body(cx);
        let footer = self.render_footer(cx);
        v_flex()
            .id("backup")
            .key_context("Backup")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(colors.background)
            .child(
                v_flex()
                    .w_full()
                    .flex_none()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .border_b_1()
                    .border_color(colors.border_variant)
                    .child(h_flex().child(modes))
                    .child(options),
            )
            .child(body)
            .child(footer)
    }
}

impl Item for BackupItem {
    fn tab_content(&self, _cx: &App) -> TabContent {
        TabContent::new(match self.mode {
            Mode::Backup => t("Backup"),
            Mode::Restore => t("Restore"),
        })
        .icon(IconName::HardDrive, Color::Accent)
    }

    fn connection(&self, _cx: &App) -> Option<ConnectionId> {
        self.connection
    }

    fn status(&self, _cx: &App) -> ItemStatus {
        let state = match &self.phase {
            Phase::Idle => None,
            Phase::Running(label) => Some(ItemState::busy(label.clone())),
            Phase::Done(label) => Some(ItemState::new(label.clone()).color(Color::Success)),
            Phase::Failed(label) => Some(ItemState::new(label.clone()).color(Color::Danger)),
        };
        ItemStatus {
            language: Some(SharedString::from(t("Backup"))),
            state,
            ..ItemStatus::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_come_from_the_connection_name() {
        assert_eq!(file_stem("Shop (prod) / EU"), "shop-prod-eu");
        assert_eq!(file_stem("../../etc"), "etc");
        assert_eq!(file_stem("   "), "backup");
    }

    #[test]
    fn only_engines_with_a_tool_are_offered() {
        assert!(can_back_up(DriverKind::Sqlite));
        assert!(can_back_up(DriverKind::Postgres));
        assert!(can_back_up(DriverKind::MariaDb));
        assert!(!can_back_up(DriverKind::Redis));
        assert!(can_restore(DriverKind::Postgres));
        assert!(!can_restore(DriverKind::MySql));
    }
}
