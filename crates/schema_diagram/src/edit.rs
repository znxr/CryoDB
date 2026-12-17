use std::sync::Arc;

use domain::{
    ColumnDefinition, ForeignKeyDefinition, ReferentialAction, TableKind, TableStats,
    TableStructure,
};
use gpui::{MouseButton, Subscription};
use session::{
    Session,
    schema_edit::{NewColumn, SchemaChange, changes_sql, supports_schema_edit, transactional_ddl},
    schema_sql::ColumnShape,
};
use ui::{Checkbox, ContextMenu, ContextMenuItem, TextInput, TextInputEvent, prelude::*};

use crate::item::SchemaDiagram;

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum FormKind {
    NewTable,
    RenameTable(String, String),
    AddColumn(String, String),
    RenameColumn(String, String, String),
    AlterColumn(String, String),
    AddForeignKey(String, String, Option<(String, String)>),
}

pub(crate) struct EditForm {
    pub kind: FormKind,
    pub first: Entity<TextInput>,
    pub second: Option<Entity<TextInput>>,
    pub third: Option<Entity<TextInput>>,
    pub nullable: bool,
    pub error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

#[derive(Default)]
pub(crate) struct EditState {
    pub pending: Vec<SchemaChange>,
    pub redo: Vec<SchemaChange>,
    pub form: Option<EditForm>,
    pub applying: Option<gpui::Task<()>>,
    pub armed: bool,
    pub error: Option<SharedString>,
}

fn same(schema: &str, name: &str, structure: &TableStructure) -> bool {
    structure.schema.as_ref() == schema && structure.name.as_ref() == name
}

fn empty_stats() -> TableStats {
    TableStats {
        rows_estimate: 0,
        total_size: Arc::from(""),
        table_size: Arc::from(""),
        index_size: Arc::from(""),
        toast_size: Arc::from(""),
        seq_scans: 0,
        index_scans: 0,
        live_tuples: 0,
        dead_tuples: 0,
        last_vacuum: Arc::from(""),
        last_analyze: Arc::from(""),
    }
}

fn definition(position: usize, column: &NewColumn) -> ColumnDefinition {
    ColumnDefinition {
        position: position as u16,
        name: Arc::from(column.name.trim()),
        data_type: Arc::from(column.data_type.trim()),
        nullable: column.nullable,
        default: None,
        primary_key: column.primary_key,
        unique: false,
        foreign_key: None,
        comment: None,
    }
}

pub(crate) fn simulate(
    base: &[TableStructure],
    changes: &[SchemaChange],
    template: Option<&TableStructure>,
) -> Vec<TableStructure> {
    let mut tables = base.to_vec();
    for change in changes {
        match change {
            SchemaChange::CreateTable {
                schema,
                name,
                columns,
            } => {
                let Some(template) = template.or(base.first()) else {
                    continue;
                };
                tables.push(TableStructure {
                    connection: template.connection,
                    schema: Arc::from(schema.as_str()),
                    name: Arc::from(name.trim()),
                    kind: TableKind::Table,
                    owner: Arc::from(""),
                    comment: None,
                    columns: columns
                        .iter()
                        .enumerate()
                        .map(|(ix, column)| definition(ix + 1, column))
                        .collect(),
                    indexes: Vec::new(),
                    foreign_keys: Vec::new(),
                    constraints: Vec::new(),
                    triggers: Vec::new(),
                    stats: empty_stats(),
                    ddl: Arc::from(""),
                });
            }
            SchemaChange::RenameTable { schema, from, to } => {
                for table in &mut tables {
                    if same(schema, from, table) {
                        table.name = Arc::from(to.trim());
                    }
                    for fk in &mut table.foreign_keys {
                        let plain = fk.references_table.rsplit('.').next().unwrap_or_default();
                        if plain == from {
                            fk.references_table = Arc::from(if schema.is_empty() {
                                to.trim().to_string()
                            } else {
                                format!("{schema}.{}", to.trim())
                            });
                        }
                    }
                }
            }
            SchemaChange::DropTable { schema, name } => {
                tables.retain(|table| !same(schema, name, table));
            }
            SchemaChange::AddColumn {
                schema,
                table,
                column,
            } => {
                if let Some(target) = tables.iter_mut().find(|t| same(schema, table, t)) {
                    let position = target.columns.len() + 1;
                    target.columns.push(definition(position, column));
                }
            }
            SchemaChange::RenameColumn {
                schema,
                table,
                from,
                to,
            } => {
                if let Some(target) = tables.iter_mut().find(|t| same(schema, table, t)) {
                    for column in &mut target.columns {
                        if column.name.as_ref() == from {
                            column.name = Arc::from(to.trim());
                        }
                    }
                    for fk in &mut target.foreign_keys {
                        for column in &mut fk.columns {
                            if column.as_ref() == from {
                                *column = Arc::from(to.trim());
                            }
                        }
                    }
                }
            }
            SchemaChange::DropColumn {
                schema,
                table,
                column,
            } => {
                if let Some(target) = tables.iter_mut().find(|t| same(schema, table, t)) {
                    target.columns.retain(|c| c.name.as_ref() != column);
                    target
                        .foreign_keys
                        .retain(|fk| !fk.columns.iter().any(|c| c.as_ref() == column));
                }
            }
            SchemaChange::AlterColumn {
                schema,
                table,
                column,
                after,
                ..
            } => {
                if let Some(target) = tables.iter_mut().find(|t| same(schema, table, t)) {
                    for definition in &mut target.columns {
                        if definition.name.as_ref() == column {
                            definition.data_type = Arc::from(after.data_type.trim());
                            definition.nullable = after.nullable;
                        }
                    }
                }
            }
            SchemaChange::AddForeignKey {
                schema,
                table,
                columns,
                target_schema,
                target_table,
                target_columns,
            } => {
                if let Some(target) = tables.iter_mut().find(|t| same(schema, table, t)) {
                    target.foreign_keys.push(ForeignKeyDefinition {
                        name: Arc::from("pending"),
                        columns: columns.iter().map(|c| Arc::from(c.as_str())).collect(),
                        references_table: Arc::from(if target_schema.is_empty() {
                            target_table.clone()
                        } else {
                            format!("{target_schema}.{target_table}")
                        }),
                        references_columns: target_columns
                            .iter()
                            .map(|c| Arc::from(c.as_str()))
                            .collect(),
                        on_delete: ReferentialAction::NoAction,
                        on_update: ReferentialAction::NoAction,
                    });
                }
            }
            SchemaChange::DropForeignKey {
                schema,
                table,
                name,
            } => {
                if let Some(target) = tables.iter_mut().find(|t| same(schema, table, t)) {
                    target.foreign_keys.retain(|fk| fk.name.as_ref() != name);
                }
            }
        }
    }
    tables
}

pub(crate) fn split_key(key: &str) -> (String, String) {
    match key.rsplit_once('.') {
        Some((schema, name)) => (schema.to_string(), name.to_string()),
        None => (String::new(), key.to_string()),
    }
}

fn list(text: &str) -> Vec<String> {
    text.split(',')
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

pub(crate) trait MenuWhen: Sized {
    fn when_editable(self, editable: bool, build: impl FnOnce(Self) -> Self) -> Self {
        if editable { build(self) } else { self }
    }
}

impl MenuWhen for ContextMenu {}

pub(crate) fn column_menu(
    menu: ContextMenu,
    weak: gpui::WeakEntity<SchemaDiagram>,
    key: String,
    column: String,
    fk: Option<String>,
) -> ContextMenu {
    let (rename, alter, fk_add, drop, fk_drop) =
        (weak.clone(), weak.clone(), weak.clone(), weak.clone(), weak);
    let (key_rename, key_alter, key_fk, key_drop, key_fk_drop) =
        (key.clone(), key.clone(), key.clone(), key.clone(), key);
    let (column_rename, column_alter, column_fk, column_drop) =
        (column.clone(), column.clone(), column.clone(), column);
    let menu = menu
        .entry(
            t("Rename column…"),
            Some(IconName::Pencil),
            move |window, cx| {
                rename
                    .update(cx, |this, cx| {
                        let table = split_key(&key_rename).1;
                        this.open_form(
                            FormKind::RenameColumn(
                                key_rename.clone(),
                                table,
                                column_rename.clone(),
                            ),
                            window,
                            cx,
                        )
                    })
                    .ok();
            },
        )
        .entry(
            t("Change type…"),
            Some(IconName::Hash),
            move |window, cx| {
                alter
                    .update(cx, |this, cx| {
                        this.open_form(
                            FormKind::AlterColumn(key_alter.clone(), column_alter.clone()),
                            window,
                            cx,
                        )
                    })
                    .ok();
            },
        )
        .entry(
            t("Add foreign key…"),
            Some(IconName::Link),
            move |window, cx| {
                fk_add
                    .update(cx, |this, cx| {
                        this.open_form(
                            FormKind::AddForeignKey(key_fk.clone(), column_fk.clone(), None),
                            window,
                            cx,
                        )
                    })
                    .ok();
            },
        );
    let menu = match fk {
        Some(name) => menu.entry(
            t("Drop foreign key"),
            Some(IconName::Unplug),
            move |_, cx| {
                fk_drop
                    .update(cx, |this, cx| {
                        let (schema, table) = split_key(&key_fk_drop);
                        this.push_change(
                            SchemaChange::DropForeignKey {
                                schema,
                                table,
                                name: name.clone(),
                            },
                            cx,
                        )
                    })
                    .ok();
            },
        ),
        None => menu,
    };
    menu.separator().item(
        ContextMenuItem::new(t("Drop column"))
            .icon(IconName::Trash)
            .danger()
            .on_click(move |_, cx| {
                drop.update(cx, |this, cx| {
                    let (schema, table) = split_key(&key_drop);
                    this.push_change(
                        SchemaChange::DropColumn {
                            schema,
                            table,
                            column: column_drop.clone(),
                        },
                        cx,
                    )
                })
                .ok();
            }),
    )
}

impl SchemaDiagram {
    pub(crate) fn fk_name(&self, key: &str, column: &str) -> Option<String> {
        let (schema, table) = split_key(key);
        self.structures
            .iter()
            .find(|structure| same(&schema, &table, structure))?
            .foreign_keys
            .iter()
            .find(|fk| fk.columns.iter().any(|c| c.as_ref() == column))
            .map(|fk| fk.name.to_string())
            .filter(|name| !name.is_empty() && name != "pending")
    }

    fn simulated_table(&self, key: &str) -> Option<TableStructure> {
        let (schema, table) = split_key(key);
        simulate(&self.structures, &self.edit.pending, None)
            .into_iter()
            .find(|structure| same(&schema, &table, structure))
    }

    pub(crate) fn column_shape(&self, key: &str, column: &str) -> Option<ColumnShape> {
        let table = self.simulated_table(key)?;
        let definition = table
            .columns
            .iter()
            .find(|definition| definition.name.as_ref() == column)?;
        Some(ColumnShape {
            data_type: definition.data_type.to_string(),
            nullable: definition.nullable,
            default: definition.default.as_deref().map(str::to_string),
        })
    }

    pub(crate) fn table_ddl(&self, key: &str) -> String {
        self.simulated_table(key)
            .map(|table| table.ddl.to_string())
            .unwrap_or_default()
    }

    pub(crate) fn can_edit(&self, cx: &App) -> bool {
        Session::global(cx)
            .read(cx)
            .connection(self.connection)
            .is_some_and(|c| supports_schema_edit(c.driver) && !c.read_only)
    }

    pub(crate) fn push_change(&mut self, change: SchemaChange, cx: &mut Context<Self>) {
        self.edit.pending.push(change);
        self.edit.redo.clear();
        self.edit.armed = false;
        self.edit.error = None;
        self.rebuild(cx);
    }

    pub(crate) fn undo_change(&mut self, cx: &mut Context<Self>) {
        if let Some(change) = self.edit.pending.pop() {
            self.edit.redo.push(change);
            self.edit.armed = false;
            self.rebuild(cx);
        }
    }

    pub(crate) fn redo_change(&mut self, cx: &mut Context<Self>) {
        if let Some(change) = self.edit.redo.pop() {
            self.edit.pending.push(change);
            self.edit.armed = false;
            self.rebuild(cx);
        }
    }

    pub(crate) fn discard_changes(&mut self, cx: &mut Context<Self>) {
        self.edit.pending.clear();
        self.edit.redo.clear();
        self.edit.armed = false;
        self.edit.error = None;
        self.rebuild(cx);
    }

    pub(crate) fn open_form(
        &mut self,
        kind: FormKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = |text: String, placeholder: &'static str, cx: &mut Context<Self>| {
            cx.new(|cx| {
                TextInput::new(cx)
                    .compact()
                    .mono()
                    .placeholder(placeholder)
                    .with_text(text)
            })
        };
        let mut nullable = true;
        let (first, second, third) = match &kind {
            FormKind::NewTable => (
                input(String::new(), t("Table name"), cx),
                Some(input(String::from("id"), t("Key column"), cx)),
                Some(input(String::from("bigint"), t("Key type"), cx)),
            ),
            FormKind::RenameTable(_, name) => (input(name.clone(), t("New name"), cx), None, None),
            FormKind::AddColumn(..) => (
                input(String::new(), t("Column name"), cx),
                Some(input(String::from("text"), t("Type"), cx)),
                None,
            ),
            FormKind::RenameColumn(_, _, column) => {
                (input(column.clone(), t("New name"), cx), None, None)
            }
            FormKind::AlterColumn(key, column) => {
                let current = self.column_shape(key, column);
                nullable = current.as_ref().is_none_or(|shape| shape.nullable);
                (
                    input(
                        current.map(|shape| shape.data_type).unwrap_or_default(),
                        t("Type"),
                        cx,
                    ),
                    None,
                    None,
                )
            }
            FormKind::AddForeignKey(_, column, Some((target, target_column))) => (
                input(column.clone(), t("Columns, comma separated"), cx),
                Some(input(
                    target.clone(),
                    t("Referenced table (schema.table)"),
                    cx,
                )),
                Some(input(target_column.clone(), t("Referenced columns"), cx)),
            ),
            FormKind::AddForeignKey(_, column, None) => {
                let target = self
                    .tables
                    .iter()
                    .find(|table| {
                        let name = column.trim_end_matches("_id");
                        table.name == name
                            || table.name == format!("{name}s")
                            || table.name == format!("{name}es")
                    })
                    .map(|table| table.key())
                    .unwrap_or_default();
                let target_columns = self
                    .tables
                    .iter()
                    .find(|table| table.key() == target)
                    .map(|table| {
                        table
                            .columns
                            .iter()
                            .filter(|column| column.key)
                            .map(|column| column.name.clone())
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default();
                (
                    input(column.clone(), t("Columns, comma separated"), cx),
                    Some(input(target, t("Referenced table (schema.table)"), cx)),
                    Some(input(target_columns, t("Referenced columns"), cx)),
                )
            }
        };
        first.read(cx).focus(window);
        let subscriptions = [Some(&first), second.as_ref(), third.as_ref()]
            .into_iter()
            .flatten()
            .map(|input| {
                cx.subscribe(input, |this, _, event: &TextInputEvent, cx| {
                    if let TextInputEvent::Submitted = event {
                        this.submit_form(cx);
                    }
                })
            })
            .collect();
        self.edit.form = Some(EditForm {
            kind,
            first,
            second,
            third,
            nullable,
            error: None,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    pub(crate) fn link_columns(
        &mut self,
        from: (usize, usize),
        to: (usize, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let column = |(ix, row): (usize, usize)| {
            let table = self.tables.get(ix)?;
            Some((table.key(), table.columns.get(row)?.clone()))
        };
        let (Some(mut source), Some(mut target)) = (column(from), column(to)) else {
            return;
        };
        if source.1.key && !target.1.key && !target.1.link {
            std::mem::swap(&mut source, &mut target);
        }
        let (schema, table) = split_key(&source.0);
        let (target_schema, target_table) = split_key(&target.0);
        let change = SchemaChange::AddForeignKey {
            schema,
            table,
            columns: vec![source.1.name.clone()],
            target_schema,
            target_table,
            target_columns: vec![target.1.name.clone()],
        };
        let driver = Session::global(cx)
            .read(cx)
            .connection(self.connection)
            .map(|connection| connection.driver);
        match driver.map(|driver| changes_sql(driver, std::slice::from_ref(&change))) {
            Some(Ok(_)) => self.push_change(change, cx),
            checked => {
                self.open_form(
                    FormKind::AddForeignKey(
                        source.0,
                        source.1.name,
                        Some((target.0, target.1.name)),
                    ),
                    window,
                    cx,
                );
                if let Some(Err(error)) = checked
                    && let Some(form) = self.edit.form.as_mut()
                {
                    form.error = Some(error.into());
                }
            }
        }
    }

    pub(crate) fn close_form(&mut self, cx: &mut Context<Self>) {
        self.edit.form = None;
        cx.notify();
    }

    pub(crate) fn schema_for_new(&self) -> String {
        self.schema
            .clone()
            .or_else(|| self.tables.first().map(|table| table.schema.clone()))
            .unwrap_or_default()
    }

    pub(crate) fn submit_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.edit.form.as_ref() else {
            return;
        };
        let text = |input: &Entity<TextInput>| input.read(cx).text().trim().to_string();
        let first = text(&form.first);
        let second = form.second.as_ref().map(text).unwrap_or_default();
        let third = form.third.as_ref().map(text).unwrap_or_default();
        let change = match &form.kind {
            FormKind::NewTable => SchemaChange::CreateTable {
                schema: self.schema_for_new(),
                name: first,
                columns: vec![NewColumn {
                    name: second,
                    data_type: third,
                    nullable: false,
                    primary_key: true,
                }],
            },
            FormKind::RenameTable(key, _) => {
                let (schema, from) = split_key(key);
                SchemaChange::RenameTable {
                    schema,
                    from,
                    to: first,
                }
            }
            FormKind::AddColumn(key, _) => {
                let (schema, table) = split_key(key);
                SchemaChange::AddColumn {
                    schema,
                    table,
                    column: NewColumn {
                        name: first,
                        data_type: second,
                        nullable: form.nullable,
                        primary_key: false,
                    },
                }
            }
            FormKind::RenameColumn(key, _, from) => {
                let (schema, table) = split_key(key);
                SchemaChange::RenameColumn {
                    schema,
                    table,
                    from: from.clone(),
                    to: first,
                }
            }
            FormKind::AlterColumn(key, column) => {
                let (schema, table) = split_key(key);
                let Some(before) = self.column_shape(key, column) else {
                    self.edit.form = None;
                    cx.notify();
                    return;
                };
                let after = ColumnShape {
                    data_type: first,
                    nullable: form.nullable,
                    default: before.default.clone(),
                };
                if after
                    .data_type
                    .eq_ignore_ascii_case(before.data_type.trim())
                    && after.nullable == before.nullable
                {
                    self.edit.form = None;
                    cx.notify();
                    return;
                }
                SchemaChange::AlterColumn {
                    schema,
                    table,
                    column: column.clone(),
                    before,
                    after,
                    ddl: self.table_ddl(key),
                }
            }
            FormKind::AddForeignKey(key, ..) => {
                let (schema, table) = split_key(key);
                let (target_schema, target_table) = split_key(&second);
                SchemaChange::AddForeignKey {
                    schema,
                    table,
                    columns: list(&first),
                    target_schema,
                    target_table,
                    target_columns: list(&third),
                }
            }
        };
        let driver = Session::global(cx)
            .read(cx)
            .connection(self.connection)
            .map(|connection| connection.driver);
        let checked = driver.map(|driver| changes_sql(driver, std::slice::from_ref(&change)));
        match checked {
            Some(Err(error)) => {
                if let Some(form) = self.edit.form.as_mut() {
                    form.error = Some(error.into());
                }
                cx.notify();
            }
            _ => {
                self.edit.form = None;
                self.push_change(change, cx);
            }
        }
    }

    pub(crate) fn pending_sql(&self, cx: &App) -> Result<Vec<String>, String> {
        let driver = Session::global(cx)
            .read(cx)
            .connection(self.connection)
            .map(|connection| connection.driver)
            .ok_or_else(|| String::from(t("The connection is gone")))?;
        changes_sql(driver, &self.edit.pending)
    }

    pub(crate) fn apply_changes(&mut self, cx: &mut Context<Self>) {
        if self.edit.pending.is_empty() || self.edit.applying.is_some() {
            return;
        }
        let statements = match self.pending_sql(cx) {
            Ok(statements) => statements,
            Err(error) => {
                self.edit.error = Some(error.into());
                cx.notify();
                return;
            }
        };
        let session = Session::global(cx);
        let production = session
            .read(cx)
            .connection(self.connection)
            .is_some_and(|c| c.environment == domain::Environment::Production);
        let destructive = self.edit.pending.iter().any(SchemaChange::is_destructive);
        if (production || destructive) && !self.edit.armed {
            self.edit.armed = true;
            cx.notify();
            return;
        }
        self.edit.armed = false;
        let connection = self.connection;
        let task = session.update(cx, |session, cx| {
            session.apply_edits(connection, statements, None, cx)
        });
        self.edit.applying = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.edit.applying = None;
                match result {
                    Ok(_) => {
                        this.edit.pending.clear();
                        this.edit.redo.clear();
                        this.edit.error = None;
                        let name = this.connection_name(cx);
                        session::notify(
                            cx,
                            domain::NotificationLevel::Success,
                            t("Schema changes applied"),
                            name,
                        );
                        Session::global(cx)
                            .update(cx, |session, cx| session.refresh_catalog(connection, cx))
                            .detach();
                        this.load(cx);
                    }
                    Err(error) => {
                        this.edit.error = Some(error.to_string().into());
                        cx.notify();
                    }
                }
            })
            .ok();
        }));
        cx.notify();
    }

    pub(crate) fn open_pending_sql(&self, window: &mut Window, cx: &mut App) {
        let Ok(statements) = self.pending_sql(cx) else {
            return;
        };
        let sql = statements
            .iter()
            .map(|statement| format!("{statement};"))
            .collect::<Vec<_>>()
            .join("\n\n");
        window.dispatch_action(
            Box::new(actions::workspace::OpenSql {
                connection: Some(self.connection),
                title: SharedString::from("schema-changes.sql"),
                sql: sql.into(),
            }),
            cx,
        );
    }

    pub(crate) fn render_form(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let form = self.edit.form.as_ref()?;
        let colors = cx.theme().colors;
        let title = match &form.kind {
            FormKind::NewTable => SharedString::from(t("New table")),
            FormKind::RenameTable(_, name) => tf("Rename table {}", &[name]).into(),
            FormKind::AddColumn(_, name) => tf("Add a column to {}", &[name]).into(),
            FormKind::RenameColumn(_, _, column) => tf("Rename column {}", &[column]).into(),
            FormKind::AlterColumn(_, column) => tf("Change column {}", &[column]).into(),
            FormKind::AddForeignKey(_, name, _) => tf("Foreign key from {}", &[name]).into(),
        };
        let labeled = |label: &'static str, input: &Entity<TextInput>| {
            v_flex()
                .gap_1()
                .child(
                    Label::new(label)
                        .size(LabelSize::XSmall)
                        .color(Color::Muted),
                )
                .child(input.clone())
        };
        let (first_label, second_label, third_label) = match &form.kind {
            FormKind::NewTable => (t("Table name"), t("Key column"), t("Key type")),
            FormKind::AddColumn(..) => (t("Column name"), t("Type"), ""),
            FormKind::AlterColumn(..) => (t("Type"), "", ""),
            FormKind::AddForeignKey(..) => (
                t("Columns, comma separated"),
                t("Referenced table (schema.table)"),
                t("Referenced columns"),
            ),
            _ => (t("New name"), "", ""),
        };
        let nullable = form.nullable;
        let show_nullable = matches!(
            form.kind,
            FormKind::AddColumn(..) | FormKind::AlterColumn(..)
        );
        Some(
            div()
                .absolute()
                .top_3()
                .left_3()
                .w(px(340.))
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(colors.border)
                .bg(colors.elevated)
                .shadow_md()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    v_flex()
                        .gap_2()
                        .child(Label::new(title).size(LabelSize::Small).semibold())
                        .child(labeled(first_label, &form.first))
                        .children(
                            form.second
                                .as_ref()
                                .map(|input| labeled(second_label, input)),
                        )
                        .children(form.third.as_ref().map(|input| labeled(third_label, input)))
                        .when(show_nullable, |this| {
                            this.child(
                                Checkbox::new("er-form-nullable", nullable)
                                    .label(t("Allow NULL"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(form) = this.edit.form.as_mut() {
                                            form.nullable = !form.nullable;
                                        }
                                        cx.notify();
                                    })),
                            )
                        })
                        .children(form.error.clone().map(|error| {
                            Label::new(error)
                                .size(LabelSize::XSmall)
                                .color(Color::Danger)
                        }))
                        .child(
                            h_flex()
                                .gap_2()
                                .justify_end()
                                .child(
                                    Button::new("er-form-cancel", t("Cancel"))
                                        .size(ButtonSize::Compact)
                                        .style(ButtonStyle::Ghost)
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.close_form(cx)),
                                        ),
                                )
                                .child(
                                    Button::new("er-form-add", t("Add to changes"))
                                        .size(ButtonSize::Compact)
                                        .style(ButtonStyle::Filled)
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.submit_form(cx)),
                                        ),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(crate) fn render_pending(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.edit.pending.is_empty() && self.edit.redo.is_empty() {
            return None;
        }
        let colors = cx.theme().colors;
        let driver_note = Session::global(cx)
            .read(cx)
            .connection(self.connection)
            .is_some_and(|c| !transactional_ddl(c.driver));
        let applying = self.edit.applying.is_some();
        let armed = self.edit.armed;
        Some(
            v_flex()
                .absolute()
                .left_3()
                .bottom_3()
                .w(px(420.))
                .max_h(px(320.))
                .p_3()
                .gap_1p5()
                .rounded_md()
                .border_1()
                .border_color(colors.warning.opacity(0.6))
                .bg(colors.elevated)
                .shadow_md()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    Label::new(if self.edit.pending.len() == 1 {
                        String::from(t("1 pending schema change"))
                    } else {
                        tf("{} pending schema changes", &[&self.edit.pending.len()])
                    })
                        .size(LabelSize::Small)
                        .semibold(),
                )
                .child(
                    v_flex()
                        .id("er-pending-list")
                        .gap_0p5()
                        .max_h(px(160.))
                        .overflow_y_scroll()
                        .children(self.edit.pending.iter().map(|change| {
                            Label::new(change.summary())
                                .size(LabelSize::XSmall)
                                .color(if change.is_destructive() {
                                    Color::Danger
                                } else {
                                    Color::Default
                                })
                        })),
                )
                .when(driver_note, |this| {
                    this.child(
                        Label::new(t(
                            "This database commits each schema change on its own, so a failure can leave earlier changes applied.",
                        ))
                        .size(LabelSize::XSmall)
                        .color(Color::Warning),
                    )
                })
                .children(self.edit.error.clone().map(|error| {
                    Label::new(error).size(LabelSize::XSmall).color(Color::Danger)
                }))
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            IconButton::new("er-undo", IconName::Undo)
                                .size(ButtonSize::Compact)
                                .disabled(self.edit.pending.is_empty() || applying)
                                .tooltip(t("Undo change"))
                                .on_click(cx.listener(|this, _, _, cx| this.undo_change(cx))),
                        )
                        .child(
                            IconButton::new("er-redo", IconName::Redo)
                                .size(ButtonSize::Compact)
                                .disabled(self.edit.redo.is_empty() || applying)
                                .tooltip(t("Redo change"))
                                .on_click(cx.listener(|this, _, _, cx| this.redo_change(cx))),
                        )
                        .child(div().flex_1())
                        .child(
                            Button::new("er-review", t("Review SQL"))
                                .size(ButtonSize::Compact)
                                .style(ButtonStyle::Ghost)
                                .disabled(self.edit.pending.is_empty())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_pending_sql(window, cx)
                                })),
                        )
                        .child(
                            Button::new("er-discard", t("Discard"))
                                .size(ButtonSize::Compact)
                                .style(ButtonStyle::Ghost)
                                .disabled(applying)
                                .on_click(cx.listener(|this, _, _, cx| this.discard_changes(cx))),
                        )
                        .child(
                            Button::new(
                                "er-apply",
                                if armed {
                                    t("Confirm and apply")
                                } else {
                                    t("Apply")
                                },
                            )
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Filled)
                            .disabled(self.edit.pending.is_empty() || applying)
                            .when(armed, |this| {
                                this.tooltip(t(
                                    "These changes drop data or run on Production. Click again to apply them.",
                                ))
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.apply_changes(cx))),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use domain::ConnectionId;

    fn table(name: &str) -> TableStructure {
        TableStructure {
            connection: ConnectionId(1),
            schema: Arc::from("public"),
            name: Arc::from(name),
            kind: TableKind::Table,
            owner: Arc::from(""),
            comment: None,
            columns: vec![definition(
                1,
                &NewColumn {
                    name: "id".into(),
                    data_type: "bigint".into(),
                    nullable: false,
                    primary_key: true,
                },
            )],
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            constraints: Vec::new(),
            triggers: Vec::new(),
            stats: empty_stats(),
            ddl: Arc::from(""),
        }
    }

    #[test]
    fn simulates_pending_changes() {
        let base = vec![table("users")];
        let changes = vec![
            SchemaChange::CreateTable {
                schema: "public".into(),
                name: "orders".into(),
                columns: vec![NewColumn {
                    name: "id".into(),
                    data_type: "bigint".into(),
                    nullable: false,
                    primary_key: true,
                }],
            },
            SchemaChange::AddColumn {
                schema: "public".into(),
                table: "orders".into(),
                column: NewColumn {
                    name: "user_id".into(),
                    data_type: "bigint".into(),
                    nullable: true,
                    primary_key: false,
                },
            },
            SchemaChange::AddForeignKey {
                schema: "public".into(),
                table: "orders".into(),
                columns: vec!["user_id".into()],
                target_schema: "public".into(),
                target_table: "users".into(),
                target_columns: vec!["id".into()],
            },
            SchemaChange::RenameTable {
                schema: "public".into(),
                from: "users".into(),
                to: "accounts".into(),
            },
        ];
        let result = simulate(&base, &changes, None);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].name.as_ref(), "accounts");
        assert_eq!(result[1].columns.len(), 2);
        assert_eq!(
            result[1].foreign_keys[0].references_table.as_ref(),
            "public.accounts"
        );
    }
}
