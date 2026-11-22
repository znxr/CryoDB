use std::{cell::Cell, collections::BTreeMap, path::PathBuf, rc::Rc, sync::Arc};

use actions::workspace::{OpenStructure, OpenTable};
use domain::{ConnectionId, ConnectionStatus, ObjectKind, TableStructure};
use gpui::{
    Bounds, ClickEvent, EventEmitter, FocusHandle, Focusable, MouseButton, MouseDownEvent,
    MouseMoveEvent, PathBuilder, Point, ScrollWheelEvent, Task, canvas, point, px, quad,
};
use session::Session;
use ui::{EmptyState, Spinner, Tooltip, prelude::*};
use workspace::{Item, ItemEvent, ItemState, ItemStatus, TabContent};

use crate::annotations::{Annotation, AnnotationKind, NotesStore, Part};
use crate::edit::MenuWhen;
use crate::model::{
    BOX_W, DiagramColumn, DiagramEdge, DiagramTable, HEADER, MAX_ROWS, ROW, auto_layout, to_svg,
};

const MIN_ZOOM: f32 = 0.1;
const HANDLE: f32 = 18.;
const DETAILED_ZOOM: f32 = 0.45;
const MAX_ZOOM: f32 = 2.;
const MAX_TABLES: usize = 250;
const MINIMAP_W: f32 = 200.;
const MINIMAP_H: f32 = 130.;

type Saved = BTreeMap<String, BTreeMap<String, (f32, f32)>>;
type Wire = (Point<Pixels>, Point<Pixels>, f32, bool, bool);

enum Drag {
    Note {
        ix: usize,
        start: Point<Pixels>,
        origin: (f32, f32, f32, f32),
        part: Part,
        moved: bool,
    },
    Pan {
        start: Point<Pixels>,
        pan: Point<Pixels>,
    },
    Node {
        ix: usize,
        start: Point<Pixels>,
        origin: (f32, f32),
        moved: bool,
    },
    Link {
        from: (usize, usize),
        cursor: Point<Pixels>,
        target: Option<(usize, usize)>,
    },
}

pub struct SchemaDiagram {
    pub(crate) connection: ConnectionId,
    pub(crate) schema: Option<String>,
    pub(crate) tables: Vec<DiagramTable>,
    pub(crate) edit: crate::edit::EditState,
    pub(crate) edges: Vec<DiagramEdge>,
    pub(crate) positions: Vec<(f32, f32)>,
    pub(crate) loading: Option<(usize, usize)>,
    pub(crate) error: Option<SharedString>,
    pub(crate) truncated: usize,
    pan: Point<Pixels>,
    pub(crate) zoom: f32,
    pub(crate) fitted: bool,
    pub(crate) viewport: Rc<Cell<Bounds<Pixels>>>,
    drag: Option<Drag>,
    pub(crate) hovered: Option<usize>,
    hit: usize,
    pub(crate) current: Option<(usize, Option<usize>)>,
    pub(crate) annotations: Vec<Annotation>,
    pub(crate) hidden: Vec<String>,
    view: Option<String>,
    views: Vec<String>,
    pub(crate) structures: Vec<TableStructure>,
    naming: Option<Entity<TextInput>>,
    _naming: Option<gpui::Subscription>,
    editing: Option<(usize, Entity<TextInput>)>,
    _editing: Option<gpui::Subscription>,
    search: Entity<TextInput>,
    task: Option<Task<()>>,
    focus_handle: FocusHandle,
    toolbar_width: ui::WidthProbe,
    pub(crate) focus_request: Option<Vec<usize>>,
}

impl EventEmitter<ItemEvent> for SchemaDiagram {}

impl Focusable for SchemaDiagram {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

const PNG_SCALE: f32 = 2.;
const PNG_MAX_SIDE: f32 = 16_000.;

fn render_png(svg: &str) -> Result<Vec<u8>, String> {
    let mut options = resvg::usvg::Options::default();
    options.fontdb_mut().load_system_fonts();
    let tree = resvg::usvg::Tree::from_str(svg, &options).map_err(|error| error.to_string())?;
    let size = tree.size();
    let scale = PNG_SCALE.min(PNG_MAX_SIDE / size.width().max(size.height()).max(1.));
    let width = (size.width() * scale).ceil() as u32;
    let height = (size.height() * scale).ceil() as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width.max(1), height.max(1))
        .ok_or_else(|| String::from("The diagram is too large to export as PNG."))?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().map_err(|error| error.to_string())
}

fn unqualified(name: &str) -> &str {
    name.rsplit('.')
        .next()
        .unwrap_or(name)
        .trim_matches(['"', '`'])
}

fn build_tables(structures: &[TableStructure]) -> (Vec<DiagramTable>, Vec<DiagramEdge>) {
    let tables: Vec<DiagramTable> = structures
        .iter()
        .map(|structure| {
            let links: Vec<&str> = structure
                .foreign_keys
                .iter()
                .flat_map(|fk| fk.columns.iter().map(|column| column.as_ref()))
                .collect();
            let single_unique = |name: &str| {
                structure.indexes.iter().any(|index| {
                    index.unique
                        && index.columns.len() == 1
                        && index.columns[0].eq_ignore_ascii_case(name)
                })
            };
            let indexed = |name: &str| {
                structure.indexes.iter().any(|index| {
                    index
                        .columns
                        .first()
                        .is_some_and(|first| first.eq_ignore_ascii_case(name))
                })
            };
            DiagramTable {
                schema: structure.schema.to_string(),
                name: structure.name.to_string(),
                columns: structure
                    .columns
                    .iter()
                    .map(|column| DiagramColumn {
                        name: column.name.to_string(),
                        ty: column.data_type.to_string(),
                        key: column.primary_key,
                        link: links.contains(&column.name.as_ref()),
                        nullable: column.nullable,
                        unique: single_unique(&column.name),
                        indexed: indexed(&column.name),
                    })
                    .collect(),
            }
        })
        .collect();
    let mut edges = Vec::new();
    for (from, structure) in structures.iter().enumerate() {
        for fk in &structure.foreign_keys {
            let target_name = unqualified(&fk.references_table);
            let target_schema = fk
                .references_table
                .rsplit_once('.')
                .map(|(schema, _)| unqualified(schema).to_string());
            let Some(to) = tables.iter().position(|table| {
                table.name.eq_ignore_ascii_case(target_name)
                    && target_schema
                        .as_deref()
                        .is_none_or(|schema| table.schema.eq_ignore_ascii_case(schema))
            }) else {
                continue;
            };
            let from_column = fk
                .columns
                .first()
                .map(|column| column.to_string())
                .unwrap_or_default();
            let to_column = fk
                .references_columns
                .first()
                .map(|column| column.to_string())
                .unwrap_or_default();
            let fk_columns: Vec<String> = fk
                .columns
                .iter()
                .map(|column| column.to_ascii_lowercase())
                .collect();
            let unique_set = |columns: &[Arc<str>]| {
                let mut set: Vec<String> = columns
                    .iter()
                    .map(|column| column.to_ascii_lowercase())
                    .collect();
                set.sort();
                let mut wanted = fk_columns.clone();
                wanted.sort();
                set == wanted
            };
            let primary: Vec<Arc<str>> = structure
                .columns
                .iter()
                .filter(|column| column.primary_key)
                .map(|column| column.name.clone())
                .collect();
            let one_to_one = (!primary.is_empty() && unique_set(&primary))
                || structure
                    .indexes
                    .iter()
                    .any(|index| index.unique && unique_set(&index.columns));
            let from_row = tables[from].column(&from_column).unwrap_or(0);
            let to_row = tables[to].column(&to_column).unwrap_or(0);
            edges.push(DiagramEdge {
                from,
                to,
                from_row,
                to_row,
                optional: tables[from]
                    .columns
                    .get(from_row)
                    .is_some_and(|column| column.nullable),
                one_to_one,
                label: format!(
                    "{}{from_column} → {}.{to_column} · {}",
                    if fk.name.is_empty() {
                        String::new()
                    } else {
                        format!("{}: ", fk.name)
                    },
                    tables[to].name,
                    if one_to_one { "1 : 1" } else { "N : 1" }
                ),
            });
        }
    }
    (tables, edges)
}

impl SchemaDiagram {
    pub fn key(connection: ConnectionId, schema: Option<&str>) -> SharedString {
        SharedString::from(format!("diagram:{}:{}", connection.0, schema.unwrap_or("")))
    }

    pub fn new(
        connection: ConnectionId,
        schema: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            TextInput::new(cx)
                .compact()
                .icon(IconName::Search)
                .placeholder(t("Find a table or column"))
        });
        cx.subscribe_in(
            &search,
            window,
            |this, _, event: &TextInputEvent, _, cx| match event {
                TextInputEvent::Submitted => this.step_match(1, cx),
                TextInputEvent::Changed => {
                    this.hit = 0;
                    this.current = None;
                    cx.notify()
                }
            },
        )
        .detach();
        let mut this = Self {
            connection,
            schema,
            tables: Vec::new(),
            edges: Vec::new(),
            positions: Vec::new(),
            loading: Some((0, 0)),
            error: None,
            truncated: 0,
            pan: point(px(0.), px(0.)),
            zoom: 1.,
            fitted: false,
            viewport: Rc::new(Cell::new(Bounds::default())),
            drag: None,
            hovered: None,
            hit: 0,
            current: None,
            annotations: Vec::new(),
            edit: Default::default(),
            hidden: Vec::new(),
            view: None,
            views: Vec::new(),
            structures: Vec::new(),
            naming: None,
            _naming: None,
            editing: None,
            _editing: None,
            search,
            task: None,
            focus_handle: cx.focus_handle(),
            toolbar_width: Default::default(),
            focus_request: None,
        };
        this.load(cx);
        this
    }

    fn base_key(&self) -> String {
        format!(
            "{}:{}",
            self.connection.0,
            self.schema.as_deref().unwrap_or("")
        )
    }

    fn layout_key(&self) -> String {
        match self.view.as_deref() {
            Some(view) => format!(
                "{}{}{view}",
                self.base_key(),
                crate::annotations::VIEW_SEPARATOR
            ),
            None => self.base_key(),
        }
    }

    fn refresh_views(&mut self, cx: &App) {
        let storage = Session::global(cx).read(cx).storage().clone();
        let saved: Saved = storage.load_diagrams::<Saved>().value;
        let notes: NotesStore = storage.load_diagram_notes::<NotesStore>().value;
        self.views = crate::annotations::view_names(
            &self.base_key(),
            saved.keys().cloned().chain(notes.keys().cloned()),
        );
    }

    pub(crate) fn rebuild(&mut self, cx: &mut Context<Self>) {
        let storage = Session::global(cx).read(cx).storage().clone();
        let saved: Saved = storage.load_diagrams::<Saved>().value;
        let notes: NotesStore = storage.load_diagram_notes::<NotesStore>().value;
        let doc = notes.get(&self.layout_key()).cloned().unwrap_or_default();
        self.annotations = doc.annotations;
        self.hidden = doc.hidden;
        let simulated = crate::edit::simulate(&self.structures, &self.edit.pending, None);
        let visible: Vec<TableStructure> = simulated
            .iter()
            .filter(|structure| {
                let key = if structure.schema.is_empty() {
                    structure.name.to_string()
                } else {
                    format!("{}.{}", structure.schema, structure.name)
                };
                !self.hidden.contains(&key)
            })
            .cloned()
            .collect();
        let (tables, edges) = build_tables(&visible);
        self.editing = None;
        self._editing = None;
        self.current = None;
        self.apply(tables, edges, saved.get(&self.layout_key()));
        self.refresh_views(cx);
        cx.notify();
    }

    fn switch_view(&mut self, view: Option<String>, cx: &mut Context<Self>) {
        if self.view == view {
            return;
        }
        self.view = view;
        self.rebuild(cx);
    }

    fn start_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| {
            TextInput::new(cx)
                .compact()
                .placeholder(t("View name, then Enter"))
        });
        input.read(cx).focus(window);
        let subscription = cx.subscribe(&input, |this, input, event: &TextInputEvent, cx| {
            if let TextInputEvent::Submitted = event {
                let name: String = input
                    .read(cx)
                    .text()
                    .trim()
                    .chars()
                    .filter(|ch| *ch != crate::annotations::VIEW_SEPARATOR)
                    .take(60)
                    .collect();
                this.naming = None;
                this._naming = None;
                if !name.is_empty() {
                    this.save_view_as(name, cx);
                }
                cx.notify();
            }
        });
        self.naming = Some(input);
        self._naming = Some(subscription);
        cx.notify();
    }

    fn save_view_as(&mut self, name: String, cx: &mut Context<Self>) {
        self.view = Some(name);
        self.save_layout(cx);
        self.save_annotations(cx);
        self.refresh_views(cx);
        cx.notify();
    }

    fn delete_view(&mut self, cx: &mut Context<Self>) {
        if self.view.is_none() {
            return;
        }
        let key = self.layout_key();
        let storage = Session::global(cx).read(cx).storage().clone();
        let mut saved: Saved = storage.load_diagrams::<Saved>().value;
        saved.remove(&key);
        let mut notes: NotesStore = storage.load_diagram_notes::<NotesStore>().value;
        notes.remove(&key);
        if let Err(error) = storage
            .save_diagrams(&saved)
            .and_then(|()| storage.save_diagram_notes(&notes))
        {
            session::notify(
                cx,
                domain::NotificationLevel::Warning,
                t("Couldn't delete the view"),
                error.to_string(),
            );
        }
        self.view = None;
        self.rebuild(cx);
    }

    fn hide_table(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(table) = self.tables.get(ix) else {
            return;
        };
        let key = table.key();
        if !self.hidden.contains(&key) {
            self.hidden.push(key);
        }
        self.save_layout(cx);
        self.save_annotations(cx);
        self.rebuild(cx);
    }

    fn show_hidden(&mut self, cx: &mut Context<Self>) {
        self.hidden.clear();
        self.save_annotations(cx);
        self.rebuild(cx);
    }

    pub(crate) fn connection_name(&self, cx: &App) -> String {
        Session::global(cx)
            .read(cx)
            .connection(self.connection)
            .map(|connection| connection.name.to_string())
            .unwrap_or_default()
    }

    pub(crate) fn load(&mut self, cx: &mut Context<Self>) {
        let connection = self.connection;
        let schema = self.schema.clone();
        self.loading = Some((0, 0));
        self.error = None;
        cx.notify();
        self.task = Some(cx.spawn(async move |this, cx| {
            let connect = cx
                .update(|cx| {
                    let session = Session::global(cx);
                    let connected = session
                        .read(cx)
                        .connection(connection)
                        .is_some_and(|c| c.status == ConnectionStatus::Connected);
                    (!connected).then(|| {
                        session.update(cx, |session, cx| session.connect(connection, None, cx))
                    })
                })
                .ok()
                .flatten();
            if let Some(connect) = connect
                && let Err(error) = connect.await
            {
                this.update(cx, |this, cx| {
                    this.loading = None;
                    this.error = Some(error.to_string().into());
                    cx.notify();
                })
                .ok();
                return;
            }
            let tables = cx
                .update(|cx| {
                    Session::global(cx)
                        .read(cx)
                        .catalog_tables(connection)
                        .into_iter()
                        .filter(|(table_schema, _)| {
                            schema
                                .as_deref()
                                .is_none_or(|schema| schema == table_schema)
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let truncated = tables.len().saturating_sub(MAX_TABLES);
            let tables: Vec<_> = tables.into_iter().take(MAX_TABLES).collect();
            let total = tables.len();
            let mut structures = Vec::with_capacity(total);
            for (ix, (table_schema, name)) in tables.into_iter().enumerate() {
                let alive = this
                    .update(cx, |this, cx| {
                        this.loading = Some((ix, total));
                        cx.notify();
                    })
                    .is_ok();
                if !alive {
                    return;
                }
                let Ok(task) = cx.update(|cx| {
                    Session::global(cx).update(cx, |session, cx| {
                        session.structure(connection, table_schema, name, cx)
                    })
                }) else {
                    return;
                };
                if let Ok(structure) = task.await {
                    structures.push(structure);
                }
            }
            this.update(cx, |this, cx| {
                this.truncated = truncated;
                this.structures = structures;
                this.rebuild(cx);
                this.loading = None;
                cx.emit(ItemEvent::UpdateTab);
                cx.notify();
            })
            .ok();
        }));
    }

    fn apply(
        &mut self,
        tables: Vec<DiagramTable>,
        edges: Vec<DiagramEdge>,
        saved: Option<&BTreeMap<String, (f32, f32)>>,
    ) {
        let auto = auto_layout(&tables, &edges);
        let known = saved.map_or(0, |saved| {
            tables
                .iter()
                .filter(|table| saved.contains_key(&table.key()))
                .count()
        });
        self.positions = if known == 0 {
            auto
        } else {
            let saved = saved.expect("known implies saved");
            let bottom = tables
                .iter()
                .filter_map(|table| saved.get(&table.key()).map(|(_, y)| y + table.height()))
                .fold(0f32, f32::max);
            tables
                .iter()
                .zip(auto)
                .map(|(table, (x, y))| {
                    saved
                        .get(&table.key())
                        .copied()
                        .unwrap_or((x, y + bottom + 160.))
                })
                .collect()
        };
        self.tables = tables;
        self.edges = edges;
        self.fitted = false;
        self.hovered = None;
    }

    pub(crate) fn save_annotations(&self, cx: &mut App) {
        let storage = Session::global(cx).read(cx).storage().clone();
        let mut notes: NotesStore = storage.load_diagram_notes::<NotesStore>().value;
        if self.annotations.is_empty() && self.hidden.is_empty() && self.view.is_none() {
            notes.remove(&self.layout_key());
        } else {
            notes.insert(
                self.layout_key(),
                crate::annotations::ViewDoc {
                    annotations: self.annotations.clone(),
                    hidden: self.hidden.clone(),
                },
            );
        }
        if let Err(error) = storage.save_diagram_notes(&notes) {
            session::notify(
                cx,
                domain::NotificationLevel::Warning,
                t("Couldn't save the diagram notes"),
                error.to_string(),
            );
        }
    }

    fn to_world(&self, position: Point<Pixels>) -> (f32, f32) {
        let local = position - self.viewport.get().origin;
        (
            f32::from(local.x - self.pan.x) / self.zoom,
            f32::from(local.y - self.pan.y) / self.zoom,
        )
    }

    fn add_annotation(
        &mut self,
        kind: AnnotationKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let viewport = self.viewport.get();
        let center = viewport.origin + point(viewport.size.width / 2., viewport.size.height / 2.);
        let (x, y) = self.to_world(center);
        self.annotations.push(Annotation::new(kind, x, y));
        self.save_annotations(cx);
        let ix = self.annotations.len() - 1;
        self.start_edit(ix, window, cx);
    }

    fn start_edit(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.annotations.get(ix) else {
            return;
        };
        let text = note.text.clone();
        let multiline = note.kind == AnnotationKind::Note;
        let input = cx.new(|cx| {
            let input = TextInput::new(cx)
                .with_text(text)
                .placeholder(if multiline {
                    t("Write a note")
                } else {
                    t("Area title")
                });
            if multiline {
                input.multiline(6)
            } else {
                input.compact()
            }
        });
        input.read(cx).focus(window);
        let subscription = cx.subscribe(&input, |this, _, event: &TextInputEvent, cx| {
            if let TextInputEvent::Submitted = event {
                this.commit_edit(cx);
            }
        });
        self.editing = Some((ix, input));
        self._editing = Some(subscription);
        cx.notify();
    }

    fn commit_edit(&mut self, cx: &mut Context<Self>) {
        let Some((ix, input)) = self.editing.take() else {
            return;
        };
        self._editing = None;
        let text = input.read(cx).text().trim_end().to_string();
        if let Some(note) = self.annotations.get_mut(ix) {
            note.text = text;
        }
        self.save_annotations(cx);
        cx.notify();
    }

    fn annotation_menu(
        &mut self,
        ix: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let weak = cx.entity().downgrade();
        let current = self.annotations.get(ix).map_or(0, |note| note.color);
        ui::deploy_context_menu(position, window, cx, move |menu, _, _| {
            let edit = weak.clone();
            let remove = weak.clone();
            let mut menu = menu.entry(t("Edit text"), Some(IconName::Pencil), move |window, cx| {
                edit.update(cx, |this, cx| this.start_edit(ix, window, cx))
                    .ok();
            });
            menu = menu.separator();
            for (color, (name, _)) in crate::annotations::COLORS.iter().enumerate() {
                let pick = weak.clone();
                let color = color as u8;
                menu = menu.item(
                    ContextMenuItem::new(t(name))
                        .checked(color == current)
                        .on_click(move |_, cx| {
                            pick.update(cx, |this, cx| {
                                if let Some(note) = this.annotations.get_mut(ix) {
                                    note.color = color;
                                }
                                this.save_annotations(cx);
                                cx.notify();
                            })
                            .ok();
                        }),
                );
            }
            menu.separator().item(
                ContextMenuItem::new(t("Delete"))
                    .icon(IconName::Trash)
                    .danger()
                    .on_click(move |_, cx| {
                        remove
                            .update(cx, |this, cx| {
                                if ix < this.annotations.len() {
                                    this.annotations.remove(ix);
                                }
                                this.editing = None;
                                this._editing = None;
                                this.save_annotations(cx);
                                cx.notify();
                            })
                            .ok();
                    }),
            )
        });
    }

    fn secondary_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (x, y) = self.to_world(event.position);
        let inside = |note: &&Annotation| {
            x >= note.x && x <= note.x + note.w && y >= note.y && y <= note.y + note.h
        };
        let over_table = self.node_at(event.position).is_some();
        let hit = self
            .annotations
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, note)| note.kind == AnnotationKind::Note)
            .find(|(_, note)| inside(note))
            .or_else(|| {
                (!over_table)
                    .then(|| {
                        self.annotations
                            .iter()
                            .enumerate()
                            .rev()
                            .find(|(_, note)| inside(note))
                    })
                    .flatten()
            })
            .map(|(ix, _)| ix);
        if let Some(ix) = hit {
            cx.stop_propagation();
            self.annotation_menu(ix, event.position, window, cx);
        }
    }

    pub(crate) fn save_layout(&self, cx: &mut App) {
        let storage = Session::global(cx).read(cx).storage().clone();
        let mut saved: Saved = storage.load_diagrams::<Saved>().value;
        let entry: BTreeMap<String, (f32, f32)> = self
            .tables
            .iter()
            .zip(&self.positions)
            .map(|(table, position)| (table.key(), *position))
            .collect();
        saved.insert(self.layout_key(), entry);
        if let Err(error) = storage.save_diagrams(&saved) {
            session::notify(
                cx,
                domain::NotificationLevel::Warning,
                t("Couldn't save the diagram layout"),
                error.to_string(),
            );
        }
    }

    fn auto_arrange(&mut self, cx: &mut Context<Self>) {
        self.positions = auto_layout(&self.tables, &self.edges);
        self.fitted = false;
        self.save_layout(cx);
        cx.notify();
    }

    pub(crate) fn world_bounds(&self, only: Option<&[usize]>) -> (f32, f32, f32, f32) {
        if self.tables.is_empty() {
            return (0., 0., 1., 1.);
        }
        self.tables
            .iter()
            .zip(&self.positions)
            .enumerate()
            .filter(|(ix, _)| only.is_none_or(|only| only.contains(ix)))
            .map(|(_, pair)| pair)
            .fold(
                (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
                |(left, top, right, bottom), (table, (x, y))| {
                    (
                        left.min(*x),
                        top.min(*y),
                        right.max(x + BOX_W),
                        bottom.max(y + table.height()),
                    )
                },
            )
    }

    fn fit(&mut self) {
        self.fit_to(None);
    }

    pub(crate) fn fit_to(&mut self, only: Option<&[usize]>) {
        let viewport = self.viewport.get();
        if viewport.size.width <= px(0.) || self.tables.is_empty() {
            return;
        }
        let (left, top, right, bottom) = self.world_bounds(only);
        let margin = 60.;
        let zoom = (f32::from(viewport.size.width) / (right - left + margin * 2.))
            .min(f32::from(viewport.size.height) / (bottom - top + margin * 2.))
            .clamp(MIN_ZOOM, 1.);
        self.zoom = zoom;
        self.pan = point(
            px((f32::from(viewport.size.width) - (right - left) * zoom) / 2. - left * zoom),
            px((f32::from(viewport.size.height) - (bottom - top) * zoom) / 2. - top * zoom),
        );
        self.fitted = true;
    }

    fn zoom_at(&mut self, factor: f32, anchor: Point<Pixels>, cx: &mut Context<Self>) {
        let next = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let model = point(
            (anchor.x - self.pan.x) / self.zoom,
            (anchor.y - self.pan.y) / self.zoom,
        );
        self.zoom = next;
        self.pan = point(anchor.x - model.x * next, anchor.y - model.y * next);
        cx.notify();
    }

    fn center_on(&mut self, x: f32, y: f32) {
        let viewport = self.viewport.get();
        self.pan = point(
            viewport.size.width / 2. - px(x * self.zoom),
            viewport.size.height / 2. - px(y * self.zoom),
        );
    }

    fn hits(&self, cx: &App) -> Vec<(usize, Option<usize>)> {
        let query = self.search.read(cx).text().trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        let mut hits = Vec::new();
        for (ix, table) in self.tables.iter().enumerate() {
            if table.key().to_lowercase().contains(&query) {
                hits.push((ix, None));
            }
            for (row, column) in table.columns.iter().enumerate().take(MAX_ROWS) {
                if column.name.to_lowercase().contains(&query) {
                    hits.push((ix, Some(row)));
                }
            }
        }
        hits
    }

    fn matches(&self, cx: &App) -> Vec<usize> {
        let mut tables: Vec<usize> = self.hits(cx).into_iter().map(|(ix, _)| ix).collect();
        tables.dedup();
        tables
    }

    fn step_match(&mut self, delta: isize, cx: &mut Context<Self>) {
        let hits = self.hits(cx);
        if hits.is_empty() {
            return;
        }
        let count = hits.len() as isize;
        let next = match self.current {
            None => 0,
            Some(_) => (self.hit as isize + delta).rem_euclid(count) as usize,
        };
        self.hit = next;
        let (ix, row) = hits[next];
        self.current = Some((ix, row));
        let (x, y) = self.positions[ix];
        if self.zoom < 0.6 {
            self.zoom = 0.8;
        }
        let target_y = match row {
            Some(row) => y + self.tables[ix].row_y(row),
            None => y + self.tables[ix].height() / 2.,
        };
        self.center_on(x + BOX_W / 2., target_y);
        self.hovered = Some(ix);
        cx.notify();
    }

    fn related(&self, ix: usize) -> Vec<usize> {
        let mut set = vec![ix];
        for edge in &self.edges {
            if edge.from == ix && !set.contains(&edge.to) {
                set.push(edge.to);
            }
            if edge.to == ix && !set.contains(&edge.from) {
                set.push(edge.from);
            }
        }
        set
    }

    fn fit_selection(&mut self, cx: &mut Context<Self>) {
        let Some(ix) = self.current.map(|(ix, _)| ix).or(self.hovered) else {
            return;
        };
        let related = self.related(ix);
        self.fit_to(Some(&related));
        cx.notify();
    }

    fn export_svg(&mut self, cx: &mut Context<Self>) {
        self.export(false, cx);
    }

    fn export_png(&mut self, cx: &mut Context<Self>) {
        self.export(true, cx);
    }

    fn export(&mut self, png: bool, cx: &mut Context<Self>) {
        let svg = to_svg(
            &self.tables,
            &self.positions,
            &self.edges,
            &self.annotations,
        );
        let name = format!(
            "{}-diagram.{}",
            self.schema
                .clone()
                .unwrap_or_else(|| self.connection_name(cx))
                .replace([' ', '/'], "-")
                .to_lowercase(),
            if png { "png" } else { "svg" }
        );
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let downloads = home.join("Downloads");
        let dir = if downloads.is_dir() { downloads } else { home };
        let picked = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let written = if png {
                cx.background_executor()
                    .spawn(async move { render_png(&svg) })
                    .await
                    .and_then(|bytes| {
                        std::fs::write(&path, bytes).map_err(|error| error.to_string())
                    })
                    .map(|()| path.clone())
            } else {
                std::fs::write(&path, svg)
                    .map(|()| path.clone())
                    .map_err(|error| error.to_string())
            };
            cx.update(|cx| match written {
                Ok(path) => session::notify(
                    cx,
                    domain::NotificationLevel::Success,
                    t("Diagram exported"),
                    path.display().to_string(),
                ),
                Err(error) => session::notify(
                    cx,
                    domain::NotificationLevel::Error,
                    t("Export failed"),
                    error,
                ),
            })
            .ok();
        })
        .detach();
    }

    fn node_at(&self, position: Point<Pixels>) -> Option<usize> {
        let origin = self.viewport.get().origin;
        let local = position - origin;
        let x = f32::from(local.x - self.pan.x) / self.zoom;
        let y = f32::from(local.y - self.pan.y) / self.zoom;
        self.tables
            .iter()
            .zip(&self.positions)
            .enumerate()
            .rev()
            .find(|(_, (table, (nx, ny)))| {
                x >= *nx && x <= nx + BOX_W && y >= *ny && y <= ny + table.height()
            })
            .map(|(ix, _)| ix)
    }

    fn column_at(&self, position: Point<Pixels>) -> Option<(usize, usize, bool)> {
        if self.zoom < DETAILED_ZOOM {
            return None;
        }
        let ix = self.node_at(position)?;
        let (x, y) = self.to_world(position);
        let (nx, ny) = self.positions[ix];
        let offset = y - ny - HEADER;
        if offset < 0. {
            return None;
        }
        let row = (offset / ROW) as usize;
        (row < self.tables[ix].shown_rows()).then_some((ix, row, x >= nx + BOX_W - HANDLE))
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            self.commit_edit(cx);
        }
        let (x, y) = self.to_world(event.position);
        let over_table = self.node_at(event.position).is_some();
        let note = crate::annotations::hit(&self.annotations, x, y)
            .filter(|(ix, _)| !over_table || self.annotations[*ix].kind == AnnotationKind::Note);
        if let Some((ix, part)) = note {
            if event.click_count >= 2 {
                self.start_edit(ix, window, cx);
                return;
            }
            let note = &self.annotations[ix];
            self.drag = Some(Drag::Note {
                ix,
                start: event.position,
                origin: (note.x, note.y, note.w, note.h),
                part,
                moved: false,
            });
            cx.notify();
            return;
        }
        if let Some((ix, row, true)) = self.column_at(event.position)
            && self.can_edit(cx)
        {
            self.drag = Some(Drag::Link {
                from: (ix, row),
                cursor: event.position,
                target: None,
            });
            cx.notify();
            return;
        }
        if let Some(ix) = self.node_at(event.position) {
            if event.click_count >= 2 {
                return;
            }
            self.drag = Some(Drag::Node {
                ix,
                start: event.position,
                origin: self.positions[ix],
                moved: false,
            });
        } else {
            self.drag = Some(Drag::Pan {
                start: event.position,
                pan: self.pan,
            });
        }
        cx.notify();
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let pressed = event.pressed_button == Some(MouseButton::Left);
        let column = matches!(self.drag, Some(Drag::Link { .. }))
            .then(|| self.column_at(event.position))
            .flatten();
        match self.drag.as_mut() {
            Some(Drag::Link {
                from,
                cursor,
                target,
            }) if pressed => {
                *cursor = event.position;
                *target = column
                    .map(|(ix, row, _)| (ix, row))
                    .filter(|hit| hit != from);
                cx.notify();
            }
            Some(Drag::Note {
                ix,
                start,
                origin,
                part,
                moved,
            }) if pressed => {
                let delta = event.position - *start;
                let (dx, dy) = (
                    f32::from(delta.x) / self.zoom,
                    f32::from(delta.y) / self.zoom,
                );
                if dx.abs() + dy.abs() > 2. {
                    *moved = true;
                }
                let (ox, oy, ow, oh) = *origin;
                if let Some(note) = self.annotations.get_mut(*ix) {
                    match part {
                        Part::Move => {
                            note.x = (ox + dx).round();
                            note.y = (oy + dy).round();
                        }
                        Part::Resize => {
                            note.w = (ow + dx).max(crate::annotations::MIN_W).round();
                            note.h = (oh + dy).max(crate::annotations::MIN_H).round();
                        }
                    }
                }
                cx.notify();
            }
            Some(Drag::Pan { start, pan }) if pressed => {
                self.pan = *pan + (event.position - *start);
                cx.notify();
            }
            Some(Drag::Node {
                ix,
                start,
                origin,
                moved,
            }) if pressed => {
                let delta = event.position - *start;
                let (dx, dy) = (
                    f32::from(delta.x) / self.zoom,
                    f32::from(delta.y) / self.zoom,
                );
                if dx.abs() + dy.abs() > 2. {
                    *moved = true;
                }
                self.positions[*ix] = ((origin.0 + dx).round(), (origin.1 + dy).round());
                cx.notify();
            }
            Some(_) => self.finish_drag(window, cx),
            None => {
                let hovered = self.node_at(event.position);
                if hovered != self.hovered {
                    self.hovered = hovered;
                    cx.notify();
                }
            }
        }
    }

    fn finish_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.drag.take() {
            Some(Drag::Node { moved: true, .. }) => self.save_layout(cx),
            Some(Drag::Note { moved: true, .. }) => self.save_annotations(cx),
            Some(Drag::Link {
                from,
                target: Some(target),
                ..
            }) => self.link_columns(from, target, window, cx),
            _ => {}
        }
        cx.notify();
    }

    fn table_action(&self, ix: usize, structure: bool) -> Option<Box<dyn gpui::Action>> {
        let table = self.tables.get(ix)?;
        let name = SharedString::from(table.key());
        Some(if structure {
            Box::new(OpenStructure {
                connection: self.connection,
                name,
            })
        } else {
            Box::new(OpenTable {
                connection: self.connection,
                name,
                kind: ObjectKind::Table,
            })
        })
    }

    fn render_canvas(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        if let Some(only) = self.focus_request.take() {
            if self.viewport.get().size.width > px(0.) {
                self.fit_to(Some(&only));
            } else {
                self.focus_request = Some(only);
            }
        }
        if !self.fitted {
            self.fit();
        }
        let zoom = self.zoom;
        let pan = self.pan;
        let viewport = self.viewport.get();
        let matches = self.matches(cx);
        let hovered = self.hovered;
        let current = self.current;
        let to_screen = move |x: f32, y: f32| point(pan.x + px(x * zoom), pan.y + px(y * zoom));
        let visible = |x: f32, y: f32, h: f32| {
            let origin = to_screen(x, y);
            let w = px(BOX_W * zoom);
            let h = px(h * zoom);
            viewport.size.width <= px(0.)
                || (origin.x + w >= px(-40.)
                    && origin.y + h >= px(-40.)
                    && origin.x <= viewport.size.width + px(40.)
                    && origin.y <= viewport.size.height + px(40.))
        };

        let wires: Vec<Wire> = self
            .edges
            .iter()
            .map(|edge| {
                let (from, to) = (&self.tables[edge.from], &self.tables[edge.to]);
                let (fx, fy) = self.positions[edge.from];
                let (tx, ty) = self.positions[edge.to];
                let rightward = tx + BOX_W / 2. >= fx + BOX_W / 2.;
                let looped = edge.from == edge.to || (tx - fx).abs() < BOX_W;
                let (sx, ex) = if looped {
                    (fx + BOX_W, tx + BOX_W)
                } else if rightward {
                    (fx + BOX_W, tx)
                } else {
                    (fx, tx + BOX_W)
                };
                let direction = if rightward || looped {
                    1.
                } else {
                    -1.
                };
                let active = hovered == Some(edge.from) || hovered == Some(edge.to);
                (
                    to_screen(sx, fy + from.row_y(edge.from_row)),
                    to_screen(ex, ty + to.row_y(edge.to_row)),
                    direction,
                    active,
                    edge.one_to_one,
                )
            })
            .collect();
        let (link, link_ends) = match &self.drag {
            Some(Drag::Link {
                from,
                cursor,
                target,
            }) => {
                let (fx, fy) = self.positions[from.0];
                let start = to_screen(fx + BOX_W, fy + HEADER + from.1 as f32 * ROW + ROW / 2.);
                let end = match target {
                    Some((ix, row)) => {
                        let (tx, ty) = self.positions[*ix];
                        let right = tx + BOX_W / 2. >= fx + BOX_W;
                        to_screen(
                            if right { tx } else { tx + BOX_W },
                            ty + HEADER + *row as f32 * ROW + ROW / 2.,
                        )
                    }
                    None => *cursor - viewport.origin,
                };
                (Some((start, end)), vec![Some(*from), *target])
            }
            _ => (None, Vec::new()),
        };
        let viewport_cell = self.viewport.clone();
        let accent = colors.accent;
        let muted = colors.text_muted.opacity(0.4);
        let self_loop = self
            .edges
            .iter()
            .map(|edge| {
                edge.from == edge.to
                    || (self.positions[edge.to].0 - self.positions[edge.from].0).abs() < BOX_W
            })
            .collect::<Vec<_>>();
        let (areas, notes, editor) = self.render_annotations(cx);
        let wire_layer = canvas(
            move |bounds, _, _| viewport_cell.set(bounds),
            move |bounds, _, window, _| {
                if let Some((start, end)) = link {
                    let (start, end) = (bounds.origin + start, bounds.origin + end);
                    let bend = ((end.x - start.x).abs() / 2.).max(px(40. * zoom));
                    let back = if end.x >= start.x { bend } else { -bend };
                    let mut path = PathBuilder::stroke(px(2.));
                    path.move_to(start);
                    path.cubic_bezier_to(
                        end,
                        point(start.x + bend, start.y),
                        point(end.x - back, end.y),
                    );
                    if let Ok(path) = path.build() {
                        window.paint_path(path, accent);
                    }
                }
                for (ix, (from, to, direction, active, one_to_one)) in wires.iter().enumerate() {
                    let color = if *active { accent } else { muted };
                    let width = px(if *active { 2. } else { 1.2 });
                    let from = bounds.origin + *from;
                    let to = bounds.origin + *to;
                    let gap = px(14. * zoom.max(0.5));
                    let mut path = PathBuilder::stroke(width);
                    path.move_to(from);
                    if self_loop[ix] {
                        let out = px(60. * zoom);
                        path.cubic_bezier_to(
                            to,
                            point(from.x + out, from.y),
                            point(to.x + out, to.y),
                        );
                    } else {
                        let bend = ((to.x - from.x).abs() / 2.).max(px(40. * zoom));
                        path.cubic_bezier_to(
                            to,
                            point(from.x + bend * *direction, from.y),
                            point(to.x - bend * *direction, to.y),
                        );
                    }
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color);
                    }
                    let spread = px(6. * zoom.max(0.5));
                    if *one_to_one {
                        let start_bar = from.x + gap * 0.6 * *direction;
                        let mut bar = PathBuilder::stroke(width);
                        bar.move_to(point(start_bar, from.y - spread));
                        bar.line_to(point(start_bar, from.y + spread));
                        if let Ok(bar) = bar.build() {
                            window.paint_path(bar, color);
                        }
                    } else {
                        let tip = point(from.x + gap * *direction, from.y);
                        for offset in [-spread, px(0.), spread] {
                            let mut foot = PathBuilder::stroke(width);
                            foot.move_to(tip);
                            foot.line_to(point(from.x, from.y + offset));
                            if let Ok(foot) = foot.build() {
                                window.paint_path(foot, color);
                            }
                        }
                    }
                    let end_direction = if self_loop[ix] { -1. } else { *direction };
                    let bar_x = to.x - gap * 0.6 * end_direction;
                    let mut bar = PathBuilder::stroke(width);
                    bar.move_to(point(bar_x, to.y - spread));
                    bar.line_to(point(bar_x, to.y + spread));
                    if let Ok(bar) = bar.build() {
                        window.paint_path(bar, color);
                    }
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let text = px(12. * zoom);
        let small = px(11. * zoom);
        let detailed = zoom >= DETAILED_ZOOM;
        let can_edit = self.can_edit(cx);
        let linking = !link_ends.is_empty();
        let boxes: Vec<AnyElement> = self
            .tables
            .iter()
            .zip(&self.positions)
            .enumerate()
            .filter(|(_, (table, (x, y)))| visible(*x, *y, table.height()))
            .map(|(ix, (table, (x, y)))| {
                let origin = to_screen(*x, *y);
                let active = hovered == Some(ix);
                let found = matches.contains(&ix);
                let rows: Vec<AnyElement> = if detailed {
                    table
                        .columns
                        .iter()
                        .take(MAX_ROWS)
                        .enumerate()
                        .map(|(row, column)| {
                            let spotted = current == Some((ix, Some(row)));
                            let linked = link_ends.contains(&Some((ix, row)));
                            let handle = can_edit && (active || linking);
                            let column_menu = can_edit.then(|| {
                                (
                                    cx.entity().downgrade(),
                                    table.key(),
                                    column.name.clone(),
                                    self.fk_name(&table.key(), &column.name),
                                )
                            });
                            h_flex()
                                .id(("er-col", ix * 1000 + row))
                                .when_some(column_menu, |this, (weak, key, name, fk)| {
                                    this.context_menu(move |menu, _, _| {
                                        crate::edit::column_menu(
                                            menu,
                                            weak.clone(),
                                            key.clone(),
                                            name.clone(),
                                            fk.clone(),
                                        )
                                    })
                                })
                                .when(spotted, |this| this.bg(colors.accent.opacity(0.22)))
                                .when(linked, |this| this.bg(colors.accent.opacity(0.3)))
                                .relative()
                                .h(px(ROW * zoom))
                                .pl(px(8. * zoom))
                                .pr(px(if can_edit { HANDLE } else { 8. } * zoom))
                                .gap(px(6. * zoom))
                                .text_size(small)
                                .child(
                                    div()
                                        .flex_none()
                                        .w(px(16. * zoom))
                                        .text_size(px(9. * zoom))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(if column.key {
                                            colors.warning
                                        } else if column.link {
                                            colors.info
                                        } else {
                                            colors.text_muted
                                        })
                                        .child(if column.key {
                                            "PK"
                                        } else if column.link {
                                            "FK"
                                        } else if column.unique {
                                            "UQ"
                                        } else if column.indexed {
                                            "IX"
                                        } else {
                                            ""
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_mono(cx)
                                        .child(column.name.clone()),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .max_w(px(90. * zoom))
                                        .truncate()
                                        .font_mono(cx)
                                        .text_color(colors.text_placeholder)
                                        .child(column.ty.clone()),
                                )
                                .when(handle, |this| {
                                    this.child(
                                        div()
                                            .id(("er-link", ix * 1000 + row))
                                            .absolute()
                                            .top_0()
                                            .right_0()
                                            .w(px(HANDLE * zoom))
                                            .h_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor(gpui::CursorStyle::Crosshair)
                                            .tooltip(Tooltip::text(t(
                                                "Drag to another column to add a foreign key",
                                            )))
                                            .child(
                                                div()
                                                    .size(px(7. * zoom))
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(colors.accent)
                                                    .when(linked, |dot| dot.bg(colors.accent)),
                                            ),
                                    )
                                })
                                .into_any_element()
                        })
                        .chain((table.hidden_rows() > 0).then(|| {
                            div()
                                .h(px(ROW * zoom))
                                .px(px(8. * zoom))
                                .text_size(small)
                                .text_color(colors.text_placeholder)
                                .child(tf("+{} more", &[&table.hidden_rows()]))
                                .into_any_element()
                        }))
                        .collect()
                } else {
                    Vec::new()
                };
                v_flex()
                    .id(("er-node", ix))
                    .absolute()
                    .left(origin.x)
                    .top(origin.y)
                    .w(px(BOX_W * zoom))
                    .h(px(table.height() * zoom))
                    .rounded(px(6. * zoom))
                    .border_1()
                    .border_color(if active || found {
                        colors.border_focused
                    } else {
                        colors.border
                    })
                    .when(found, |this| this.border_2())
                    .bg(colors.elevated)
                    .overflow_hidden()
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if event.click_count() >= 2
                            && let Some(action) = this.table_action(ix, true)
                        {
                            window.dispatch_action(action, cx);
                        }
                    }))
                    .context_menu({
                        let weak = cx.entity().downgrade();
                        let editable = can_edit;
                        let table_key = table.key();
                        let table_name = table.name.clone();
                        move |menu, _, _| {
                            let (data, structure, hide) =
                                (weak.clone(), weak.clone(), weak.clone());
                            menu.entry(t("Open data"), Some(IconName::Table), move |window, cx| {
                                let action = data
                                    .upgrade()
                                    .and_then(|view| view.read(cx).table_action(ix, false));
                                if let Some(action) = action {
                                    window.dispatch_action(action, cx);
                                }
                            })
                            .entry(
                                t("View structure"),
                                Some(IconName::Table2),
                                move |window, cx| {
                                    let action = structure
                                        .upgrade()
                                        .and_then(|view| view.read(cx).table_action(ix, true));
                                    if let Some(action) = action {
                                        window.dispatch_action(action, cx);
                                    }
                                },
                            )
                            .when_editable(editable, |menu| {
                                let (rename, add, drop) = (weak.clone(), weak.clone(), weak.clone());
                                let (key_rename, key_add, key_drop) =
                                    (table_key.clone(), table_key.clone(), table_key.clone());
                                let (name_rename, name_add) = (table_name.clone(), table_name.clone());
                                menu.separator()
                                    .entry(t("Rename table…"), Some(IconName::Pencil), move |window, cx| {
                                        rename
                                            .update(cx, |this, cx| {
                                                this.open_form(
                                                    crate::edit::FormKind::RenameTable(
                                                        key_rename.clone(),
                                                        name_rename.clone(),
                                                    ),
                                                    window,
                                                    cx,
                                                )
                                            })
                                            .ok();
                                    })
                                    .entry(t("Add column…"), Some(IconName::Plus), move |window, cx| {
                                        add.update(cx, |this, cx| {
                                            this.open_form(
                                                crate::edit::FormKind::AddColumn(
                                                    key_add.clone(),
                                                    name_add.clone(),
                                                ),
                                                window,
                                                cx,
                                            )
                                        })
                                        .ok();
                                    })
                                    .item(
                                        ContextMenuItem::new(t("Drop table"))
                                            .icon(IconName::Trash)
                                            .danger()
                                            .on_click(move |_, cx| {
                                                drop.update(cx, |this, cx| {
                                                    let (schema, name) =
                                                        crate::edit::split_key(&key_drop);
                                                    this.push_change(
                                                        session::schema_edit::SchemaChange::DropTable {
                                                            schema,
                                                            name,
                                                        },
                                                        cx,
                                                    )
                                                })
                                                .ok();
                                            }),
                                    )
                            })
                            .separator()
                            .entry(
                                t("Hide from this view"),
                                Some(IconName::EyeOff),
                                move |_, cx| {
                                    hide.update(cx, |this, cx| this.hide_table(ix, cx)).ok();
                                },
                            )
                        }
                    })
                    .child(
                        h_flex()
                            .h(px(HEADER * zoom))
                            .flex_none()
                            .px(px(8. * zoom))
                            .gap(px(6. * zoom))
                            .text_size(text)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .bg(if active || found {
                                colors.accent_muted
                            } else {
                                colors.element
                            })
                            .border_b_1()
                            .border_color(colors.border_variant)
                            .cursor(gpui::CursorStyle::OpenHand)
                            .child(div().min_w_0().truncate().child(table.key())),
                    )
                    .children(rows)
                    .into_any_element()
            })
            .collect();

        let labels = self
            .edges
            .iter()
            .filter(|edge| hovered == Some(edge.from) && edge.from != edge.to)
            .map(|edge| {
                let (fx, fy) = self.positions[edge.from];
                let (tx, ty) = self.positions[edge.to];
                let mid = to_screen(
                    (fx + tx + BOX_W) / 2.,
                    (fy + self.tables[edge.from].row_y(edge.from_row)
                        + ty
                        + self.tables[edge.to].row_y(edge.to_row))
                        / 2.,
                );
                div()
                    .absolute()
                    .left(mid.x - px(90.))
                    .top(mid.y - px(10.))
                    .w(px(180.))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .px_1p5()
                            .rounded_sm()
                            .bg(colors.elevated)
                            .border_1()
                            .border_color(colors.border_focused)
                            .text_size(px(11.))
                            .font_mono(cx)
                            .text_color(colors.text_accent)
                            .child(edge.label.clone()),
                    )
            })
            .collect::<Vec<_>>();

        let roomy = viewport.size.width >= px(760.) && viewport.size.height >= px(460.);
        let minimap = roomy.then(|| self.render_minimap(cx));
        div()
            .id("er-canvas")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .bg(colors.editor)
            .cursor(match self.drag {
                Some(Drag::Pan { .. }) | Some(Drag::Node { .. }) | Some(Drag::Note { .. }) => {
                    gpui::CursorStyle::ClosedHand
                }
                Some(Drag::Link { .. }) => gpui::CursorStyle::Crosshair,
                None => gpui::CursorStyle::Arrow,
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.mouse_down(event, window, cx)
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.secondary_down(event, window, cx)
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                this.mouse_move(event, window, cx)
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.finish_drag(window, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.finish_drag(window, cx)),
            )
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, _, cx| {
                let delta = event.delta.pixel_delta(px(24.));
                if event.modifiers.control || event.modifiers.platform {
                    let origin = this.viewport.get().origin;
                    let factor = (1. - f32::from(delta.y) / 400.).clamp(0.5, 1.5);
                    this.zoom_at(factor, event.position - origin, cx);
                } else {
                    this.pan += delta;
                    cx.notify();
                }
                cx.stop_propagation();
            }))
            .children(areas)
            .child(wire_layer)
            .children(boxes)
            .children(notes)
            .children(labels)
            .children(editor)
            .children(self.render_form(cx))
            .children(self.render_pending(cx))
            .children(minimap)
            .into_any_element()
    }

    fn render_annotations(
        &self,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, Vec<AnyElement>, Option<AnyElement>) {
        let colors = cx.theme().colors;
        let zoom = self.zoom;
        let pan = self.pan;
        let to_screen = move |x: f32, y: f32| point(pan.x + px(x * zoom), pan.y + px(y * zoom));
        let editing = self.editing.as_ref().map(|(ix, _)| *ix);
        let mut areas = Vec::new();
        let mut notes = Vec::new();
        for (ix, note) in self.annotations.iter().enumerate() {
            let origin = to_screen(note.x, note.y);
            let color = note.hsla();
            let handle = div()
                .absolute()
                .right_0()
                .bottom_0()
                .size(px(crate::annotations::HANDLE * zoom))
                .border_r_2()
                .border_b_2()
                .border_color(color.opacity(0.7));
            match note.kind {
                AnnotationKind::Area => areas.push(
                    div()
                        .absolute()
                        .left(origin.x)
                        .top(origin.y)
                        .w(px(note.w * zoom))
                        .h(px(note.h * zoom))
                        .rounded(px(10. * zoom))
                        .border_1()
                        .border_color(color.opacity(0.55))
                        .bg(color.opacity(0.07))
                        .child(
                            div()
                                .h(px(crate::annotations::AREA_HEADER * zoom))
                                .px(px(10. * zoom))
                                .flex()
                                .items_center()
                                .text_size(px(12. * zoom))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(color)
                                .cursor_move()
                                .when(editing != Some(ix), |this| {
                                    this.child(if note.text.is_empty() {
                                        SharedString::from(t("Area"))
                                    } else {
                                        SharedString::from(note.text.clone())
                                    })
                                }),
                        )
                        .child(handle)
                        .into_any_element(),
                ),
                AnnotationKind::Note => notes.push(
                    div()
                        .absolute()
                        .left(origin.x)
                        .top(origin.y)
                        .w(px(note.w * zoom))
                        .h(px(note.h * zoom))
                        .p(px(8. * zoom))
                        .rounded(px(6. * zoom))
                        .border_1()
                        .border_color(color.opacity(0.6))
                        .bg(colors.elevated.blend(color.opacity(0.2)))
                        .shadow_sm()
                        .overflow_hidden()
                        .cursor_move()
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.annotation_menu(ix, event.position, window, cx);
                            }),
                        )
                        .text_size(px(12. * zoom))
                        .text_color(colors.text)
                        .when(editing != Some(ix), |this| {
                            this.child(if note.text.is_empty() {
                                div()
                                    .text_color(colors.text_placeholder)
                                    .child(t("Double-click to write"))
                            } else {
                                div().child(note.text.clone())
                            })
                        })
                        .child(handle)
                        .into_any_element(),
                ),
            }
        }
        let editor = self.editing.as_ref().and_then(|(ix, input)| {
            let note = self.annotations.get(*ix)?;
            let origin = to_screen(note.x, note.y);
            let width = (note.w * zoom).max(180.);
            Some(
                div()
                    .absolute()
                    .left(origin.x)
                    .top(origin.y)
                    .w(px(width))
                    .p_1()
                    .rounded_md()
                    .bg(colors.elevated)
                    .border_1()
                    .border_color(colors.accent)
                    .shadow_md()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(input.clone())
                    .into_any_element(),
            )
        });
        (areas, notes, editor)
    }

    fn render_view_select(&self, cx: &mut Context<Self>) -> Select {
        let weak = cx.entity().downgrade();
        let label = match self.view.as_deref() {
            Some(view) => format!("{} · {view}", t("View")),
            None => format!("{} · {}", t("View"), t("Default")),
        };
        let mut options = Vec::new();
        let default = weak.clone();
        options.push(
            SelectOption::new(t("Default"))
                .selected(self.view.is_none())
                .on_select(move |_, cx| {
                    default
                        .update(cx, |this, cx| this.switch_view(None, cx))
                        .ok();
                }),
        );
        for name in &self.views {
            let pick = weak.clone();
            let chosen = name.clone();
            options.push(
                SelectOption::new(SharedString::from(name.clone()))
                    .selected(self.view.as_deref() == Some(name.as_str()))
                    .on_select(move |_, cx| {
                        pick.update(cx, |this, cx| this.switch_view(Some(chosen.clone()), cx))
                            .ok();
                    }),
            );
        }
        let save = weak.clone();
        options.push(
            SelectOption::new(t("Save as new view…"))
                .icon(IconName::Plus)
                .on_select(move |window, cx| {
                    save.update(cx, |this, cx| this.start_naming(window, cx))
                        .ok();
                }),
        );
        if !self.hidden.is_empty() {
            let show = weak.clone();
            options.push(
                SelectOption::new(t("Show hidden tables"))
                    .icon(IconName::Eye)
                    .detail(self.hidden.len().to_string())
                    .on_select(move |_, cx| {
                        show.update(cx, |this, cx| this.show_hidden(cx)).ok();
                    }),
            );
        }
        if self.view.is_some() {
            let delete = weak;
            options.push(
                SelectOption::new(t("Delete this view"))
                    .icon(IconName::Trash)
                    .on_select(move |_, cx| {
                        delete.update(cx, |this, cx| this.delete_view(cx)).ok();
                    }),
            );
        }
        Select::new("er-view", label)
            .icon(IconName::Layers)
            .size(ButtonSize::Compact)
            .options(options)
    }

    fn render_minimap(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let (left, top, right, bottom) = self.world_bounds(None);
        let scale = (MINIMAP_W / (right - left).max(1.)).min(MINIMAP_H / (bottom - top).max(1.));
        let rects: Vec<(f32, f32, f32, f32)> = self
            .tables
            .iter()
            .zip(&self.positions)
            .map(|(table, (x, y))| {
                (
                    (x - left) * scale,
                    (y - top) * scale,
                    BOX_W * scale,
                    table.height() * scale,
                )
            })
            .collect();
        let viewport = self.viewport.get();
        let view = (
            (f32::from(-self.pan.x) / self.zoom - left) * scale,
            (f32::from(-self.pan.y) / self.zoom - top) * scale,
            f32::from(viewport.size.width) / self.zoom * scale,
            f32::from(viewport.size.height) / self.zoom * scale,
        );
        let (node_color, frame) = (colors.text_muted.opacity(0.5), colors.accent);
        div()
            .absolute()
            .bottom_3()
            .right_3()
            .w(px(MINIMAP_W + 12.))
            .h(px(MINIMAP_H + 12.))
            .p(px(6.))
            .rounded_md()
            .border_1()
            .border_color(colors.border_variant)
            .bg(colors.elevated.opacity(0.92))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let viewport = this.viewport.get();
                    let map_origin = viewport.origin
                        + point(
                            viewport.size.width - px(MINIMAP_W + 12. + 12. - 6.),
                            viewport.size.height - px(MINIMAP_H + 12. + 12. - 6.),
                        );
                    let local = event.position - map_origin;
                    let x = f32::from(local.x) / scale + left;
                    let y = f32::from(local.y) / scale + top;
                    this.center_on(x, y);
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        for (x, y, w, h) in &rects {
                            window.paint_quad(quad(
                                Bounds::new(
                                    bounds.origin + point(px(*x), px(*y)),
                                    gpui::size(px(w.max(1.)), px(h.max(1.))),
                                ),
                                px(1.),
                                node_color,
                                px(0.),
                                gpui::transparent_black(),
                                gpui::BorderStyle::default(),
                            ));
                        }
                        let (x, y, w, h) = view;
                        let (left, top) = (x.max(0.), y.max(0.));
                        let (right, bottom) = ((x + w).min(MINIMAP_W), (y + h).min(MINIMAP_H));
                        if right <= left || bottom <= top {
                            return;
                        }
                        window.paint_quad(quad(
                            Bounds::new(
                                bounds.origin + point(px(left), px(top)),
                                gpui::size(px(right - left), px(bottom - top)),
                            ),
                            px(2.),
                            gpui::transparent_black(),
                            px(1.5),
                            frame,
                            gpui::BorderStyle::default(),
                        ));
                    },
                )
                .size_full(),
            )
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let hit_count = self.hits(cx).len();
        let compact = self.toolbar_width.below(1500.);
        let narrow = self.toolbar_width.below(1100.);
        let probe = self.toolbar_width.probe(cx.entity_id());
        let title = format!(
            "{} · {}",
            self.connection_name(cx),
            self.schema
                .clone()
                .unwrap_or_else(|| String::from(t("all schemas")))
        );
        let mut summary = tf(
            "{} tables · {} relations",
            &[&self.tables.len(), &self.edges.len()],
        );
        if self.truncated > 0 {
            summary.push_str(&tf(" · {} more not shown", &[&self.truncated]));
        }
        h_flex()
            .relative()
            .w_full()
            .flex_none()
            .flex_wrap()
            .gap_2()
            .px_3()
            .py_1p5()
            .border_b_1()
            .border_color(colors.border_variant)
            .bg(ui::chrome_background(cx))
            .child(probe)
            .child(
                div()
                    .min_w_0()
                    .max_w(rems_from_px(320.))
                    .child(Label::new(title).size(LabelSize::Small).medium().truncate()),
            )
            .when(!narrow, |this| {
                this.child(
                    Label::new(summary)
                        .size(LabelSize::XSmall)
                        .color(Color::Muted),
                )
            })
            .child(self.render_view_select(cx))
            .children(
                self.naming
                    .clone()
                    .map(|input| div().w(rems_from_px(180.)).child(input)),
            )
            .child(div().flex_1())
            .child(
                div()
                    .w(rems_from_px(if narrow { 160. } else { 220. }))
                    .child(self.search.clone()),
            )
            .when(hit_count > 0, |this| {
                this.child(
                    Label::new(format!(
                        "{}/{hit_count}",
                        self.current.map_or(0, |_| self.hit + 1)
                    ))
                    .size(LabelSize::XSmall)
                    .color(Color::Muted)
                    .mono(),
                )
                .child(
                    IconButton::new("er-previous-match", IconName::ChevronUp)
                        .size(ButtonSize::Compact)
                        .tooltip(t("Previous match"))
                        .on_click(cx.listener(|this, _, _, cx| this.step_match(-1, cx))),
                )
                .child(
                    IconButton::new("er-next-match", IconName::ChevronDown)
                        .size(ButtonSize::Compact)
                        .tooltip(t("Next match (Enter)"))
                        .on_click(cx.listener(|this, _, _, cx| this.step_match(1, cx))),
                )
            })
            .child(
                IconButton::new("er-fit-selection", IconName::Maximize2)
                    .size(ButtonSize::Compact)
                    .disabled(self.current.is_none() && self.hovered.is_none())
                    .tooltip(t("Fit the selected table and its relations"))
                    .on_click(cx.listener(|this, _, _, cx| this.fit_selection(cx))),
            )
            .child(
                IconButton::new("er-zoom-out", IconName::Minus)
                    .size(ButtonSize::Compact)
                    .tooltip(t("Zoom out"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let viewport = this.viewport.get();
                        this.zoom_at(
                            0.8,
                            point(viewport.size.width / 2., viewport.size.height / 2.),
                            cx,
                        )
                    })),
            )
            .child(
                div().w(px(44.)).text_center().child(
                    Label::new(format!("{:.0}%", self.zoom * 100.))
                        .size(LabelSize::XSmall)
                        .color(Color::Muted)
                        .mono(),
                ),
            )
            .child(
                IconButton::new("er-zoom-in", IconName::Plus)
                    .size(ButtonSize::Compact)
                    .tooltip(t("Zoom in"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let viewport = this.viewport.get();
                        this.zoom_at(
                            1.25,
                            point(viewport.size.width / 2., viewport.size.height / 2.),
                            cx,
                        )
                    })),
            )
            .child(
                IconButton::new("er-fit", IconName::Maximize)
                    .size(ButtonSize::Compact)
                    .tooltip(t("Fit to view"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.fitted = false;
                        cx.notify();
                    })),
            )
            .child(compact_button(
                compact,
                "er-arrange",
                t("Auto layout"),
                IconName::Wand,
                t("Place related tables next to each other again"),
                cx.listener(|this, _, _, cx| this.auto_arrange(cx)),
            ))
            .when(self.can_edit(cx), |this| {
                this.child(compact_button(
                    compact,
                    "er-new-table",
                    t("Table"),
                    IconName::Table,
                    t("Add a table to the pending schema changes"),
                    cx.listener(|this, _, window, cx| {
                        this.open_form(crate::edit::FormKind::NewTable, window, cx)
                    }),
                ))
            })
            .child(compact_button(
                compact,
                "er-add-area",
                t("Area"),
                IconName::Layers,
                t("Add a colored area to group tables"),
                cx.listener(|this, _, window, cx| {
                    this.add_annotation(AnnotationKind::Area, window, cx)
                }),
            ))
            .child(compact_button(
                compact,
                "er-add-note",
                t("Note"),
                IconName::MessageSquare,
                t("Add a note"),
                cx.listener(|this, _, window, cx| {
                    this.add_annotation(AnnotationKind::Note, window, cx)
                }),
            ))
            .child(compact_button(
                compact,
                "er-export-png",
                t("Export PNG"),
                IconName::Download,
                t("Export PNG"),
                cx.listener(|this, _, _, cx| this.export_png(cx)),
            ))
            .child(compact_button(
                compact,
                "er-export",
                t("Export SVG"),
                IconName::FileCode,
                t("Export SVG"),
                cx.listener(|this, _, _, cx| this.export_svg(cx)),
            ))
            .child(
                IconButton::new("er-reload", IconName::Refresh)
                    .size(ButtonSize::Compact)
                    .tooltip(t("Reload the schema"))
                    .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
            )
    }
}

fn compact_button(
    compact: bool,
    id: &'static str,
    label: &'static str,
    icon: IconName,
    tooltip: &'static str,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    if compact {
        IconButton::new(id, icon)
            .size(ButtonSize::Compact)
            .tooltip(tooltip)
            .on_click(handler)
            .into_any_element()
    } else {
        Button::new(id, label)
            .icon(icon)
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Ghost)
            .tooltip(tooltip)
            .on_click(handler)
            .into_any_element()
    }
}

impl Render for SchemaDiagram {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        if (!self.fitted || self.focus_request.is_some())
            && !self.tables.is_empty()
            && self.loading.is_none()
        {
            cx.on_next_frame(window, |this, _, cx| {
                if !this.fitted || this.focus_request.is_some() {
                    cx.notify();
                }
            });
        }
        let body = if let Some((done, total)) = self.loading {
            h_flex()
                .flex_1()
                .justify_center()
                .items_center()
                .gap_2()
                .child(Spinner::new().id("er-loading").size(IconSize::Small))
                .child(
                    Label::new(if total == 0 {
                        String::from(t("Reading the catalog…"))
                    } else {
                        tf("Reading table {} of {}…", &[&(done + 1), &total])
                    })
                    .color(Color::Muted),
                )
                .into_any_element()
        } else if let Some(error) = self.error.clone() {
            div()
                .flex_1()
                .p_6()
                .child(EmptyState::new(
                    IconName::AlertTriangle,
                    t("Couldn't load the schema"),
                    error,
                ))
                .into_any_element()
        } else if self.tables.is_empty() {
            div()
                .flex_1()
                .p_6()
                .child(EmptyState::new(
                    IconName::Table,
                    t("No tables"),
                    t("This schema has no tables to draw."),
                ))
                .into_any_element()
        } else {
            self.render_canvas(cx)
        };
        let hint = (self.loading.is_none()
            && !self.tables.is_empty()
            && self.edit.pending.is_empty()
            && !self.toolbar_width.below(1100.))
        .then(|| {
            div().absolute().bottom_2().left_3().child(
                Label::new(t("Drag tables to arrange · Drag the background to pan · Ctrl + scroll to zoom · Double-click a table to open it"))
                    .size(LabelSize::XSmall)
                    .color(Color::Placeholder),
            )
        });
        v_flex()
            .id("schema-diagram")
            .key_context("SchemaDiagram")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(colors.background)
            .child(self.render_toolbar(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(body)
                    .children(hint),
            )
    }
}

impl Item for SchemaDiagram {
    fn tab_content(&self, cx: &App) -> TabContent {
        TabContent::new(tf(
            "{} · diagram",
            &[&self
                .schema
                .clone()
                .unwrap_or_else(|| self.connection_name(cx))],
        ))
        .icon(IconName::Workflow, Color::Accent)
    }

    fn dedup_key(&self, _cx: &App) -> Option<SharedString> {
        Some(Self::key(self.connection, self.schema.as_deref()))
    }

    fn connection(&self, _cx: &App) -> Option<ConnectionId> {
        Some(self.connection)
    }

    fn status(&self, _cx: &App) -> ItemStatus {
        ItemStatus {
            language: Some(SharedString::from(t("Diagram"))),
            rows: Some(self.tables.len()),
            state: self.loading.map(|_| ItemState::busy(t("Loading"))),
            ..ItemStatus::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DiagramColumn, DiagramTable};

    #[test]
    fn renders_diagrams_to_png() {
        let tables = vec![DiagramTable {
            schema: String::new(),
            name: String::from("users"),
            columns: vec![DiagramColumn {
                name: String::from("id"),
                ty: String::from("integer"),
                key: true,
                link: false,
                nullable: false,
                unique: true,
                indexed: true,
            }],
        }];
        let svg = to_svg(&tables, &[(0., 0.)], &[], &[]);
        let png = render_png(&svg).expect("png");
        assert_eq!(&png[1..4], b"PNG");
    }
}
