use std::{rc::Rc, time::Duration};

use domain::TableStructure;
use gpui::{App, Context, Entity, Task, Window};
use serde_json::Value;
use session::{
    Session,
    schema_edit::{NewColumn, SchemaChange, changes_sql},
    schema_sql::ColumnShape,
};
use workspace::{DiagramToolCall, Workspace, set_diagram_tools};

use crate::annotations::{AREA_HEADER, Annotation, AnnotationKind, COLORS};
use crate::edit::{simulate, split_key};
use crate::item::SchemaDiagram;
use crate::model::BOX_W;

const LOAD_TIMEOUT: Duration = Duration::from_secs(180);
const POLL: Duration = Duration::from_millis(100);
const AREA_PAD: f32 = 40.;
const GRID_GAP: f32 = 60.;
const NOTE_GAP: f32 = 40.;
const MAX_NAME: usize = 60;
const MAX_NOTE: usize = 2_000;
const MAX_CHANGES: usize = 50;
const SUMMARY_COLUMNS: usize = 12;
const SUMMARY_RELATIONS: usize = 300;

pub(crate) fn register(cx: &mut App) {
    set_diagram_tools(Rc::new(run), cx);
}

fn run(
    workspace: &mut Workspace,
    call: DiagramToolCall,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Task<Result<String, String>> {
    let entity = match target(workspace, &call, window, cx) {
        Ok(entity) => entity,
        Err(error) => return Task::ready(Err(error)),
    };
    let DiagramToolCall {
        name, arguments, ..
    } = call;
    cx.spawn_in(window, async move |_, cx| {
        let mut waited = Duration::ZERO;
        loop {
            let state = cx
                .update(|_, cx| {
                    let diagram = entity.read(cx);
                    (diagram.loading.is_some(), diagram.error.clone())
                })
                .map_err(|_| String::from("The diagram was closed."))?;
            match state {
                (_, Some(error)) => return Err(format!("The diagram couldn't load: {error}")),
                (false, None) => break,
                (true, None) if waited >= LOAD_TIMEOUT => {
                    return Err(String::from(
                        "The diagram is still loading. Try again shortly.",
                    ));
                }
                (true, None) => {
                    cx.background_executor().timer(POLL).await;
                    waited += POLL;
                }
            }
        }
        cx.update(|_, cx| entity.update(cx, |diagram, cx| diagram.agent(&name, &arguments, cx)))
            .map_err(|_| String::from("The diagram was closed."))?
    })
}

fn target(
    workspace: &mut Workspace,
    call: &DiagramToolCall,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<Entity<SchemaDiagram>, String> {
    let open = |workspace: &mut Workspace,
                connection,
                schema: Option<String>,
                window: &mut Window,
                cx: &mut Context<Workspace>| {
        workspace.open_or_activate(
            SchemaDiagram::key(connection, schema.as_deref()),
            window,
            cx,
            move |window, cx| SchemaDiagram::new(connection, schema, window, cx),
        )
    };
    let no_connection =
        || String::from("No connection is active. Pick one with list_connections first.");
    if call.name == "diagram_open" {
        let connection = call.connection.ok_or_else(no_connection)?;
        return Ok(open(workspace, connection, call.schema.clone(), window, cx));
    }
    if let Some(active) = workspace.active_item_as::<SchemaDiagram>() {
        return Ok(active);
    }
    let existing = workspace.items_of_type::<SchemaDiagram>().find(|diagram| {
        call.connection
            .is_none_or(|connection| diagram.read(cx).connection == connection)
    });
    if let Some(existing) = existing {
        let (connection, schema) = {
            let diagram = existing.read(cx);
            (diagram.connection, diagram.schema.clone())
        };
        return Ok(open(workspace, connection, schema, window, cx));
    }
    let connection = call.connection.ok_or_else(no_connection)?;
    Ok(open(workspace, connection, None, window, cx))
}

fn text<'a>(arguments: &'a Value, key: &str) -> Option<&'a str> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn texts(arguments: &Value, list: &str, single: &str) -> Vec<String> {
    match arguments.get(list) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect(),
        Some(Value::String(items)) => items
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect(),
        _ => text(arguments, single)
            .map(str::to_string)
            .into_iter()
            .collect(),
    }
}

fn truncate(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

fn structure_key(structure: &TableStructure) -> String {
    if structure.schema.is_empty() {
        structure.name.to_string()
    } else {
        format!("{}.{}", structure.schema, structure.name)
    }
}

fn find_key<'a>(keys: impl Iterator<Item = &'a str> + Clone, name: &str) -> Result<String, String> {
    let wanted = name.trim().trim_matches('"').to_lowercase();
    if let Some(found) = keys.clone().find(|key| key.to_lowercase() == wanted) {
        return Ok(found.to_string());
    }
    let plain: Vec<&str> = keys
        .filter(|key| {
            key.rsplit('.')
                .next()
                .is_some_and(|last| last.to_lowercase() == wanted)
        })
        .collect();
    match plain.as_slice() {
        [one] => Ok(one.to_string()),
        [] => Err(format!(
            "No table named {name} on the diagram. Call diagram_open to list its tables."
        )),
        _ => Err(format!(
            "{name} matches several tables ({}). Use schema.table.",
            plain.join(", ")
        )),
    }
}

fn overlaps(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

fn bool_arg(arguments: &Value, key: &str) -> Option<bool> {
    arguments.get(key).and_then(Value::as_bool)
}

impl SchemaDiagram {
    pub(crate) fn agent(
        &mut self,
        name: &str,
        arguments: &Value,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        match name {
            "diagram_open" => Ok(self.agent_summary(cx)),
            "diagram_focus" => self.agent_focus(arguments, cx),
            "diagram_arrange" => Ok(self.agent_arrange(cx)),
            "diagram_area" => self.agent_area(arguments, cx),
            "diagram_note" => self.agent_note(arguments, cx),
            "diagram_change" => self.agent_change(arguments, cx),
            other => Err(format!("Unknown diagram tool {other}.")),
        }
    }

    fn table_rect(&self, ix: usize) -> (f32, f32, f32, f32) {
        let (x, y) = self.positions[ix];
        (x, y, BOX_W, self.tables[ix].height())
    }

    fn visible_index(&self, key: &str) -> Option<usize> {
        self.tables.iter().position(|table| table.key() == key)
    }

    fn show_table(&mut self, name: &str, cx: &mut Context<Self>) -> Result<usize, String> {
        let keys: Vec<String> = self
            .tables
            .iter()
            .map(|table| table.key())
            .chain(self.hidden.iter().cloned())
            .collect();
        let key = find_key(keys.iter().map(String::as_str), name)?;
        if self.hidden.contains(&key) {
            self.hidden.retain(|hidden| hidden != &key);
            self.save_annotations(cx);
            self.rebuild(cx);
        }
        self.visible_index(&key)
            .ok_or_else(|| format!("{name} isn't drawn on the diagram."))
    }

    fn agent_summary(&self, cx: &App) -> String {
        let mut out = format!(
            "Schema diagram of {}{} with {} tables. Coordinates are not needed; refer to tables by name.\n",
            self.connection_name(cx),
            self.schema
                .as_deref()
                .map(|schema| format!(" (schema {schema})"))
                .unwrap_or_default(),
            self.tables.len()
        );
        for table in &self.tables {
            let columns: Vec<String> = table
                .columns
                .iter()
                .take(SUMMARY_COLUMNS)
                .map(|column| {
                    let mut text = format!("{} {}", column.name, column.ty);
                    if column.key {
                        text.push_str(" PK");
                    }
                    if column.link {
                        text.push_str(" FK");
                    }
                    text
                })
                .collect();
            let more = table.columns.len().saturating_sub(SUMMARY_COLUMNS);
            out.push_str(&format!("- {}: {}", table.key(), columns.join(", ")));
            if more > 0 {
                out.push_str(&format!(", … {more} more"));
            }
            out.push('\n');
        }
        if !self.edges.is_empty() {
            out.push_str("Relations:\n");
            for edge in self.edges.iter().take(SUMMARY_RELATIONS) {
                let from = &self.tables[edge.from];
                let to = &self.tables[edge.to];
                out.push_str(&format!(
                    "- {}.{} → {}.{}\n",
                    from.key(),
                    from.columns
                        .get(edge.from_row)
                        .map_or("?", |column| column.name.as_str()),
                    to.key(),
                    to.columns
                        .get(edge.to_row)
                        .map_or("?", |column| column.name.as_str()),
                ));
            }
        }
        let areas: Vec<&str> = self
            .annotations
            .iter()
            .filter(|note| note.kind == AnnotationKind::Area)
            .map(|note| note.text.as_str())
            .collect();
        if !areas.is_empty() {
            out.push_str(&format!("Areas: {}\n", areas.join(", ")));
        }
        let notes = self
            .annotations
            .iter()
            .filter(|note| note.kind == AnnotationKind::Note)
            .count();
        if notes > 0 {
            out.push_str(&format!("Notes: {notes}\n"));
        }
        if !self.hidden.is_empty() {
            out.push_str(&format!("Hidden tables: {}\n", self.hidden.join(", ")));
        }
        if !self.edit.pending.is_empty() {
            out.push_str(&format!(
                "Pending schema changes not applied yet: {}\n",
                self.edit
                    .pending
                    .iter()
                    .map(SchemaChange::summary)
                    .collect::<Vec<_>>()
                    .join("; ")
            ));
        }
        if self.truncated > 0 {
            out.push_str(&format!(
                "{} more tables were left out of the diagram.\n",
                self.truncated
            ));
        }
        out
    }

    fn agent_focus(&mut self, arguments: &Value, cx: &mut Context<Self>) -> Result<String, String> {
        let names = texts(arguments, "tables", "table");
        if names.is_empty() {
            return Err(String::from("diagram_focus needs a table."));
        }
        let mut found = Vec::new();
        for name in &names {
            let ix = self.show_table(name, cx)?;
            if !found.contains(&ix) {
                found.push(ix);
            }
        }
        let first = found[0];
        let row = text(arguments, "column").and_then(|column| self.tables[first].column(column));
        if let Some(column) = text(arguments, "column")
            && row.is_none()
        {
            return Err(format!(
                "{} has no column named {column}.",
                self.tables[first].key()
            ));
        }
        self.current = Some((first, row));
        self.hovered = Some(first);
        self.focus_request = Some(found.clone());
        cx.notify();
        let keys: Vec<String> = found.iter().map(|ix| self.tables[*ix].key()).collect();
        Ok(format!("Focused {} on the diagram.", keys.join(", ")))
    }

    fn agent_arrange(&mut self, cx: &mut Context<Self>) -> String {
        self.positions = crate::model::auto_layout(&self.tables, &self.edges);
        self.fitted = false;
        self.focus_request = None;
        self.save_layout(cx);
        cx.notify();
        String::from("Rearranged the diagram: related tables are grouped in layers.")
    }

    fn agent_area(&mut self, arguments: &Value, cx: &mut Context<Self>) -> Result<String, String> {
        let name = text(arguments, "name")
            .map(|name| truncate(name, MAX_NAME))
            .ok_or_else(|| String::from("diagram_area needs a name."))?;
        let names = texts(arguments, "tables", "table");
        if names.is_empty() {
            return Err(String::from("diagram_area needs at least one table."));
        }
        let mut members = Vec::new();
        for table in &names {
            let ix = self.show_table(table, cx)?;
            if !members.contains(&ix) {
                members.push(ix);
            }
        }
        let others: Vec<usize> = (0..self.tables.len())
            .filter(|ix| !members.contains(ix))
            .collect();
        let rect = self.area_rect(&members);
        let crowded = others.iter().any(|ix| overlaps(rect, self.table_rect(*ix)));
        let moved = crowded;
        if crowded {
            self.pack(&members, &others);
            self.save_layout(cx);
        }
        let rect = self.area_rect(&members);
        let existing = self.annotations.iter().position(|note| {
            note.kind == AnnotationKind::Area && note.text.eq_ignore_ascii_case(&name)
        });
        let color = match text(arguments, "color") {
            Some(color) => COLORS
                .iter()
                .position(|(label, _)| label.eq_ignore_ascii_case(color))
                .ok_or_else(|| {
                    format!(
                        "Unknown color {color}. Use one of {}.",
                        COLORS
                            .iter()
                            .map(|(label, _)| label.to_lowercase())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })? as u8,
            None => match existing {
                Some(ix) => self.annotations[ix].color,
                None => {
                    (self
                        .annotations
                        .iter()
                        .filter(|note| note.kind == AnnotationKind::Area)
                        .count()
                        % COLORS.len()) as u8
                }
            },
        };
        let area = Annotation {
            kind: AnnotationKind::Area,
            x: rect.0.round(),
            y: rect.1.round(),
            w: rect.2.round(),
            h: rect.3.round(),
            color,
            text: name.clone(),
        };
        match existing {
            Some(ix) => self.annotations[ix] = area,
            None => self.annotations.insert(0, area),
        }
        self.save_annotations(cx);
        self.current = None;
        self.focus_request = Some(members.clone());
        cx.notify();
        let keys: Vec<String> = members.iter().map(|ix| self.tables[*ix].key()).collect();
        Ok(format!(
            "{} the area {name} around {}{}.",
            if existing.is_some() { "Redrew" } else { "Drew" },
            keys.join(", "),
            if moved {
                " (moved those tables next to each other first)"
            } else {
                ""
            }
        ))
    }

    fn area_rect(&self, members: &[usize]) -> (f32, f32, f32, f32) {
        let (left, top, right, bottom) = members.iter().fold(
            (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
            |(left, top, right, bottom), ix| {
                let (x, y, w, h) = self.table_rect(*ix);
                (left.min(x), top.min(y), right.max(x + w), bottom.max(y + h))
            },
        );
        (
            left - AREA_PAD,
            top - AREA_PAD - AREA_HEADER,
            right - left + AREA_PAD * 2.,
            bottom - top + AREA_PAD * 2. + AREA_HEADER,
        )
    }

    fn pack(&mut self, members: &[usize], others: &[usize]) {
        let right = others
            .iter()
            .map(|ix| {
                let (x, _, w, _) = self.table_rect(*ix);
                x + w
            })
            .chain(
                self.annotations
                    .iter()
                    .filter(|note| note.kind == AnnotationKind::Area)
                    .map(|note| note.x + note.w),
            )
            .fold(f32::MIN, f32::max);
        let top = (0..self.tables.len())
            .map(|ix| self.positions[ix].1)
            .fold(f32::MAX, f32::min);
        let origin_x = if right == f32::MIN {
            0.
        } else {
            right + AREA_PAD * 4.
        };
        let origin_y = if top == f32::MAX { 0. } else { top };
        let columns = (members.len() as f32).sqrt().ceil().max(1.) as usize;
        let mut y = origin_y + AREA_HEADER;
        for row in members.chunks(columns) {
            let height = row
                .iter()
                .map(|ix| self.tables[*ix].height())
                .fold(0f32, f32::max);
            for (column, ix) in row.iter().enumerate() {
                self.positions[*ix] = (
                    origin_x + AREA_PAD + column as f32 * (BOX_W + GRID_GAP),
                    y + AREA_PAD,
                );
            }
            y += height + GRID_GAP;
        }
    }

    fn agent_note(&mut self, arguments: &Value, cx: &mut Context<Self>) -> Result<String, String> {
        let body = text(arguments, "text")
            .map(|body| truncate(body, MAX_NOTE))
            .ok_or_else(|| String::from("diagram_note needs text."))?;
        let anchor = match text(arguments, "table") {
            Some(table) => Some(self.show_table(table, cx)?),
            None => None,
        };
        let mut note = Annotation::new(AnnotationKind::Note, 0., 0.);
        let lines = body
            .lines()
            .map(|line| line.chars().count() / 28 + 1)
            .sum::<usize>();
        note.h = note.h.max(40. + lines.min(30) as f32 * 18.);
        note.text = body;
        let (mut x, mut y) = match anchor {
            Some(ix) => {
                let (x, y, w, _) = self.table_rect(ix);
                (x + w + NOTE_GAP, y)
            }
            None => {
                let (_, top, right, _) = self.world_bounds(None);
                (right + NOTE_GAP * 2., top)
            }
        };
        for _ in 0..40 {
            let rect = (x, y, note.w, note.h);
            let tables = (0..self.tables.len()).any(|ix| overlaps(rect, self.table_rect(ix)));
            let notes = self.annotations.iter().any(|other| {
                other.kind == AnnotationKind::Note
                    && overlaps(rect, (other.x, other.y, other.w, other.h))
            });
            if !tables && !notes {
                break;
            }
            if tables && anchor.is_some() && !notes {
                x += BOX_W + NOTE_GAP;
            } else {
                y += note.h + NOTE_GAP / 2.;
            }
        }
        note.x = x.round();
        note.y = y.round();
        self.annotations.push(note);
        self.save_annotations(cx);
        self.current = anchor.map(|ix| (ix, None));
        let focus = anchor.map(|ix| vec![ix]);
        self.focus_request = focus;
        cx.notify();
        Ok(match anchor {
            Some(ix) => format!("Pinned a note next to {}.", self.tables[ix].key()),
            None => String::from("Added a note to the diagram."),
        })
    }

    fn agent_change(
        &mut self,
        arguments: &Value,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        if !self.can_edit(cx) {
            return Err(String::from(
                "This connection can't be edited from the diagram (it is read-only or the engine isn't supported).",
            ));
        }
        if self.edit.applying.is_some() {
            return Err(String::from(
                "Pending changes are being applied. Try again shortly.",
            ));
        }
        let driver = Session::global(cx)
            .read(cx)
            .connection(self.connection)
            .map(|connection| connection.driver)
            .ok_or_else(|| String::from("The connection is gone."))?;
        let items = match arguments.get("changes") {
            Some(Value::Array(items)) => items.clone(),
            _ => vec![arguments.clone()],
        };
        if items.is_empty() {
            return Err(String::from("diagram_change needs at least one change."));
        }
        if items.len() > MAX_CHANGES {
            return Err(format!("At most {MAX_CHANGES} changes per call."));
        }
        let template = self.structures.first().cloned();
        let mut batch: Vec<SchemaChange> = Vec::new();
        let mut touched = Vec::new();
        for (ix, item) in items.iter().enumerate() {
            let pending: Vec<SchemaChange> =
                self.edit.pending.iter().chain(&batch).cloned().collect();
            let state = simulate(&self.structures, &pending, template.as_ref());
            let change = self
                .agent_parse(item, &state)
                .map_err(|error| format!("Change {}: {error} Nothing was queued.", ix + 1))?;
            changes_sql(driver, std::slice::from_ref(&change))
                .map_err(|error| format!("Change {}: {error} Nothing was queued.", ix + 1))?;
            touched.push(changed_key(&change));
            batch.push(change);
        }
        let sql =
            changes_sql(driver, &batch).map_err(|error| format!("{error} Nothing was queued."))?;
        let count = batch.len();
        self.edit.pending.extend(batch);
        self.edit.redo.clear();
        self.edit.armed = false;
        self.edit.error = None;
        self.rebuild(cx);
        let focus: Vec<usize> = touched
            .iter()
            .filter_map(|key| key.as_deref().and_then(|key| self.visible_index(key)))
            .collect();
        if let Some(first) = focus.first() {
            self.current = Some((*first, None));
            self.focus_request = Some(focus);
        }
        cx.notify();
        Ok(format!(
            "Queued {count} change{} on the diagram for the user to review. Nothing has run yet: the user applies them from the diagram's pending changes bar. SQL that will run:\n{}",
            if count == 1 { "" } else { "s" },
            sql.join(";\n")
        ))
    }

    fn agent_parse(&self, item: &Value, state: &[TableStructure]) -> Result<SchemaChange, String> {
        let action = text(item, "action").ok_or_else(|| String::from("missing action."))?;
        let keys: Vec<String> = state.iter().map(structure_key).collect();
        let table_name = || text(item, "table").ok_or_else(|| format!("{action} needs a table."));
        let existing = || -> Result<(String, String, String), String> {
            let key = find_key(keys.iter().map(String::as_str), table_name()?)?;
            let (schema, table) = split_key(&key);
            Ok((key, schema, table))
        };
        let structure = |key: &str| {
            state
                .iter()
                .find(|structure| structure_key(structure) == key)
                .cloned()
        };
        let column_of = |key: &str, column: &str| -> Result<String, String> {
            structure(key)
                .and_then(|table| {
                    table
                        .columns
                        .iter()
                        .find(|definition| definition.name.eq_ignore_ascii_case(column))
                        .map(|definition| definition.name.to_string())
                })
                .ok_or_else(|| format!("{key} has no column named {column}."))
        };
        let required = |key: &str| {
            text(item, key)
                .map(str::to_string)
                .ok_or_else(|| format!("{action} needs {key}."))
        };
        Ok(match action {
            "create_table" => {
                let name = table_name()?;
                if find_key(keys.iter().map(String::as_str), name).is_ok() {
                    return Err(format!("{name} already exists."));
                }
                let (schema, name) = if name.contains('.') {
                    split_key(name)
                } else {
                    (self.schema_for_new(), name.to_string())
                };
                let columns: Vec<NewColumn> = item
                    .get("columns")
                    .and_then(Value::as_array)
                    .map(|columns| {
                        columns
                            .iter()
                            .map(|column| NewColumn {
                                name: text(column, "name").unwrap_or_default().to_string(),
                                data_type: text(column, "type").unwrap_or_default().to_string(),
                                nullable: bool_arg(column, "nullable").unwrap_or(true),
                                primary_key: bool_arg(column, "primary_key").unwrap_or(false),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if columns.is_empty() {
                    return Err(String::from("create_table needs columns."));
                }
                SchemaChange::CreateTable {
                    schema,
                    name,
                    columns: columns
                        .into_iter()
                        .map(|column| NewColumn {
                            nullable: column.nullable && !column.primary_key,
                            ..column
                        })
                        .collect(),
                }
            }
            "rename_table" => {
                let (_, schema, from) = existing()?;
                SchemaChange::RenameTable {
                    schema,
                    from,
                    to: required("to")?,
                }
            }
            "drop_table" => {
                let (_, schema, name) = existing()?;
                SchemaChange::DropTable { schema, name }
            }
            "add_column" => {
                let (key, schema, table) = existing()?;
                let column = required("column")?;
                if column_of(&key, &column).is_ok() {
                    return Err(format!("{key} already has a column named {column}."));
                }
                SchemaChange::AddColumn {
                    schema,
                    table,
                    column: NewColumn {
                        name: column,
                        data_type: required("type")?,
                        nullable: bool_arg(item, "nullable").unwrap_or(true),
                        primary_key: false,
                    },
                }
            }
            "rename_column" => {
                let (key, schema, table) = existing()?;
                SchemaChange::RenameColumn {
                    schema,
                    table,
                    from: column_of(&key, &required("column")?)?,
                    to: required("to")?,
                }
            }
            "drop_column" => {
                let (key, schema, table) = existing()?;
                SchemaChange::DropColumn {
                    schema,
                    table,
                    column: column_of(&key, &required("column")?)?,
                }
            }
            "alter_column" => {
                let (key, schema, table) = existing()?;
                let column = column_of(&key, &required("column")?)?;
                let found = structure(&key).ok_or_else(|| format!("{key} is gone."))?;
                let definition = found
                    .columns
                    .iter()
                    .find(|definition| definition.name.as_ref() == column)
                    .ok_or_else(|| format!("{key} has no column named {column}."))?;
                let before = ColumnShape {
                    data_type: definition.data_type.to_string(),
                    nullable: definition.nullable,
                    default: definition.default.as_deref().map(str::to_string),
                };
                let after = ColumnShape {
                    data_type: text(item, "type")
                        .map(str::to_string)
                        .unwrap_or_else(|| before.data_type.clone()),
                    nullable: bool_arg(item, "nullable").unwrap_or(before.nullable),
                    default: before.default.clone(),
                };
                if after
                    .data_type
                    .eq_ignore_ascii_case(before.data_type.trim())
                    && after.nullable == before.nullable
                {
                    return Err(format!(
                        "{key}.{column} already has that type and NULL setting."
                    ));
                }
                SchemaChange::AlterColumn {
                    schema,
                    table,
                    column,
                    before,
                    after,
                    ddl: found.ddl.to_string(),
                }
            }
            "add_foreign_key" => {
                let (key, schema, table) = existing()?;
                let target = text(item, "references_table")
                    .ok_or_else(|| String::from("add_foreign_key needs references_table."))?;
                let target_key = find_key(keys.iter().map(String::as_str), target)?;
                let columns = texts(item, "columns", "column")
                    .iter()
                    .map(|column| column_of(&key, column))
                    .collect::<Result<Vec<_>, _>>()?;
                let target_columns = texts(item, "references_columns", "references_column")
                    .iter()
                    .map(|column| column_of(&target_key, column))
                    .collect::<Result<Vec<_>, _>>()?;
                if columns.is_empty() || columns.len() != target_columns.len() {
                    return Err(String::from(
                        "add_foreign_key needs as many columns as references_columns.",
                    ));
                }
                let (target_schema, target_table) = split_key(&target_key);
                SchemaChange::AddForeignKey {
                    schema,
                    table,
                    columns,
                    target_schema,
                    target_table,
                    target_columns,
                }
            }
            "drop_foreign_key" => {
                let (key, schema, table) = existing()?;
                let found = structure(&key).ok_or_else(|| format!("{key} is gone."))?;
                let name = match (text(item, "constraint"), text(item, "column")) {
                    (Some(name), _) => found
                        .foreign_keys
                        .iter()
                        .find(|fk| fk.name.eq_ignore_ascii_case(name))
                        .map(|fk| fk.name.to_string()),
                    (None, Some(column)) => found
                        .foreign_keys
                        .iter()
                        .find(|fk| fk.columns.iter().any(|c| c.eq_ignore_ascii_case(column)))
                        .map(|fk| fk.name.to_string()),
                    (None, None) => {
                        return Err(String::from("drop_foreign_key needs constraint or column."));
                    }
                }
                .filter(|name| !name.is_empty() && name != "pending")
                .ok_or_else(|| format!("{key} has no such saved foreign key."))?;
                SchemaChange::DropForeignKey {
                    schema,
                    table,
                    name,
                }
            }
            other => return Err(format!("unknown action {other}.")),
        })
    }
}

fn changed_key(change: &SchemaChange) -> Option<String> {
    let key = |schema: &str, table: &str| {
        Some(if schema.is_empty() {
            table.trim().to_string()
        } else {
            format!("{schema}.{}", table.trim())
        })
    };
    match change {
        SchemaChange::CreateTable { schema, name, .. } => key(schema, name),
        SchemaChange::RenameTable { schema, to, .. } => key(schema, to),
        SchemaChange::DropTable { .. } => None,
        SchemaChange::AddColumn { schema, table, .. }
        | SchemaChange::RenameColumn { schema, table, .. }
        | SchemaChange::DropColumn { schema, table, .. }
        | SchemaChange::AlterColumn { schema, table, .. }
        | SchemaChange::AddForeignKey { schema, table, .. }
        | SchemaChange::DropForeignKey { schema, table, .. } => key(schema, table),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_tables_by_plain_or_qualified_name() {
        let keys = ["public.users", "public.orders", "audit.orders"];
        assert_eq!(
            find_key(keys.iter().copied(), "USERS").unwrap(),
            "public.users"
        );
        assert_eq!(
            find_key(keys.iter().copied(), "audit.orders").unwrap(),
            "audit.orders"
        );
        assert!(find_key(keys.iter().copied(), "orders").is_err());
        assert!(find_key(keys.iter().copied(), "missing").is_err());
    }

    #[test]
    fn reads_lists_from_arrays_strings_or_single_values() {
        let value = serde_json::json!({"tables": ["a", " b "], "column": "c", "list": "x, y"});
        assert_eq!(texts(&value, "tables", "table"), ["a", "b"]);
        assert_eq!(texts(&value, "columns", "column"), ["c"]);
        assert_eq!(texts(&value, "list", "none"), ["x", "y"]);
        assert!(texts(&value, "nothing", "none").is_empty());
    }

    #[test]
    fn rectangles_overlap_only_when_they_share_area() {
        assert!(overlaps((0., 0., 10., 10.), (5., 5., 10., 10.)));
        assert!(!overlaps((0., 0., 10., 10.), (10., 0., 10., 10.)));
    }
}
