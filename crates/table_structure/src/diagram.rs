use std::{cell::Cell, collections::BTreeMap, rc::Rc};

use actions::workspace::OpenStructure;
use domain::TableStructure;
use gpui::{
    Bounds, MouseButton, MouseDownEvent, MouseMoveEvent, PathBuilder, Point, ScrollWheelEvent,
    canvas, point, px,
};
use ui::prelude::*;

use crate::{item::TableStructureItem, util::unqualified};

const BOX_W: f32 = 230.;
const HEADER: f32 = 30.;
const ROW: f32 = 22.;
const PAD: f32 = 8.;
const SIDE_GAP: f32 = 150.;
const COLUMN_GAP: f32 = 70.;
const STACK_GAP: f32 = 22.;
const PER_COLUMN: usize = 8;
const MAX_ROWS: usize = 16;
const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 2.;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum RelationsView {
    #[default]
    Diagram,
    List,
}

#[derive(Default)]
pub(crate) struct DiagramState {
    pub pan: Cell<Point<Pixels>>,
    pub zoom: Cell<f32>,
    pub fitted: Cell<bool>,
    pub viewport: Rc<Cell<Bounds<Pixels>>>,
    pub drag: Option<(Point<Pixels>, Point<Pixels>)>,
    pub hovered: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Key,
    Link,
}

struct Node {
    title: SharedString,
    target: Option<SharedString>,
    rows: Vec<(SharedString, Mark)>,
    hidden: usize,
    x: f32,
    y: f32,
}

impl Node {
    fn height(&self) -> f32 {
        let rows = self.rows.len() + usize::from(self.hidden > 0);
        HEADER + rows.max(1) as f32 * ROW + PAD
    }

    fn row_y(&self, row: usize) -> f32 {
        self.y
            + HEADER
            + row.min(self.rows.len().saturating_sub(1)) as f32 * ROW
            + ROW / 2.
            + PAD / 2.
    }
}

struct Edge {
    target: usize,
    from_row: usize,
    to_row: usize,
    label: SharedString,
    right: bool,
}

struct Layout {
    nodes: Vec<Node>,
    edges: Vec<Edge>,
}

fn row_index(rows: &[(SharedString, Mark)], name: &str) -> usize {
    rows.iter()
        .position(|(row, _)| row.as_ref() == name)
        .unwrap_or(0)
}

fn layout(structure: &TableStructure, title: SharedString) -> Layout {
    let mut own: Vec<(SharedString, Mark)> = structure
        .columns
        .iter()
        .filter(|column| column.primary_key)
        .map(|column| (SharedString::from(column.name.to_string()), Mark::Key))
        .collect();
    for fk in &structure.foreign_keys {
        for column in &fk.columns {
            if !own.iter().any(|(name, _)| name.as_ref() == column.as_ref()) {
                own.push((SharedString::from(column.to_string()), Mark::Link));
            }
        }
    }
    let hidden = own.len().saturating_sub(MAX_ROWS);
    own.truncate(MAX_ROWS);
    let mut nodes = vec![Node {
        title,
        target: None,
        rows: own,
        hidden,
        x: 0.,
        y: 0.,
    }];

    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (ix, fk) in structure.foreign_keys.iter().enumerate() {
        groups
            .entry(fk.references_table.to_string())
            .or_default()
            .push(ix);
    }
    let mut targets: Vec<(String, Vec<usize>)> = groups.into_iter().collect();
    let source_row = |fks: &Vec<usize>| {
        fks.iter()
            .filter_map(|fk| structure.foreign_keys[*fk].columns.first())
            .map(|column| row_index(&nodes[0].rows, column))
            .min()
            .unwrap_or(0)
    };
    targets.sort_by_key(|(_, fks)| source_row(fks));

    let mut target_node = BTreeMap::new();
    for (table, fks) in &targets {
        let mut rows: Vec<(SharedString, Mark)> = Vec::new();
        for fk in fks {
            for column in &structure.foreign_keys[*fk].references_columns {
                if !rows
                    .iter()
                    .any(|(name, _)| name.as_ref() == column.as_ref())
                {
                    rows.push((SharedString::from(column.to_string()), Mark::Key));
                }
            }
        }
        let hidden = rows.len().saturating_sub(MAX_ROWS);
        rows.truncate(MAX_ROWS);
        target_node.insert(table.clone(), nodes.len());
        nodes.push(Node {
            title: SharedString::from(table.clone()),
            target: Some(SharedString::from(unqualified(table).to_string())),
            rows,
            hidden,
            x: 0.,
            y: 0.,
        });
    }

    let center = nodes[0].height() / 2.;
    let mut sides: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
    for (ix, node) in (1..nodes.len()).enumerate() {
        sides[ix % 2].push(node);
    }
    let mut right_of = BTreeMap::new();
    for (side, members) in sides.iter().enumerate() {
        let right = side == 0;
        let columns = members.len().div_ceil(PER_COLUMN).max(1);
        let per_column = members.len().div_ceil(columns).max(1);
        for (column, chunk) in members.chunks(per_column).enumerate() {
            let total: f32 = chunk.iter().map(|ix| nodes[*ix].height()).sum::<f32>()
                + STACK_GAP * chunk.len().saturating_sub(1) as f32;
            let mut y = center - total / 2.;
            let offset = column as f32 * (BOX_W + COLUMN_GAP);
            let x = if right {
                BOX_W + SIDE_GAP + offset
            } else {
                -(SIDE_GAP + BOX_W) - offset
            };
            for ix in chunk {
                nodes[*ix].x = x;
                nodes[*ix].y = y;
                y += nodes[*ix].height() + STACK_GAP;
                right_of.insert(*ix, right);
            }
        }
    }

    let edges = structure
        .foreign_keys
        .iter()
        .filter_map(|fk| {
            let target = *target_node.get(fk.references_table.as_ref())?;
            let from = fk.columns.first().map(|column| column.to_string())?;
            let to = fk
                .references_columns
                .first()
                .map(|column| column.to_string())
                .unwrap_or_default();
            Some(Edge {
                target,
                from_row: row_index(&nodes[0].rows, &from),
                to_row: row_index(&nodes[target].rows, &to),
                label: SharedString::from(format!("{from} → {to}")),
                right: right_of.get(&target).copied().unwrap_or(true),
            })
        })
        .collect();
    Layout { nodes, edges }
}

fn bounds_of(nodes: &[Node]) -> (f32, f32, f32, f32) {
    nodes.iter().fold(
        (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
        |(left, top, right, bottom), node| {
            (
                left.min(node.x),
                top.min(node.y),
                right.max(node.x + BOX_W),
                bottom.max(node.y + node.height()),
            )
        },
    )
}

fn fit(state: &DiagramState, nodes: &[Node]) {
    let viewport = state.viewport.get();
    if viewport.size.width <= px(0.) || viewport.size.height <= px(0.) {
        return;
    }
    let (left, top, right, bottom) = bounds_of(nodes);
    let margin = 48.;
    let width = right - left + margin * 2.;
    let height = bottom - top + margin * 2.;
    let zoom = (f32::from(viewport.size.width) / width)
        .min(f32::from(viewport.size.height) / height)
        .clamp(MIN_ZOOM, 1.);
    let pan = point(
        px((f32::from(viewport.size.width) - (right - left) * zoom) / 2. - left * zoom),
        px((f32::from(viewport.size.height) - (bottom - top) * zoom) / 2. - top * zoom),
    );
    state.zoom.set(zoom);
    state.pan.set(pan);
    state.fitted.set(true);
}

impl TableStructureItem {
    fn zoom_at(&mut self, factor: f32, anchor: Point<Pixels>, cx: &mut Context<Self>) {
        let state = &self.diagram;
        let zoom = state.zoom.get().max(MIN_ZOOM);
        let next = (zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let pan = state.pan.get();
        let model = point((anchor.x - pan.x) / zoom, (anchor.y - pan.y) / zoom);
        state.zoom.set(next);
        state
            .pan
            .set(point(anchor.x - model.x * next, anchor.y - model.y * next));
        cx.notify();
    }

    fn zoom_center(&mut self, factor: f32, cx: &mut Context<Self>) {
        let viewport = self.diagram.viewport.get();
        let center = point(viewport.size.width / 2., viewport.size.height / 2.);
        self.zoom_at(factor, center, cx);
    }

    pub(crate) fn reset_diagram(&mut self) {
        self.diagram.fitted.set(false);
        self.diagram.hovered = None;
    }

    pub(crate) fn render_diagram(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let connection = self.connection;
        let Layout { nodes, edges } =
            layout(&self.structure, SharedString::from(self.qualified_name()));
        let state = &self.diagram;
        if !state.fitted.get() {
            fit(state, &nodes);
        }
        let zoom = state.zoom.get().max(MIN_ZOOM);
        let pan = state.pan.get();
        let hovered = state.hovered;
        let to_screen = move |x: f32, y: f32| point(pan.x + px(x * zoom), pan.y + px(y * zoom));

        let segments: Vec<(Point<Pixels>, Point<Pixels>, bool)> = edges
            .iter()
            .map(|edge| {
                let source = &nodes[0];
                let target = &nodes[edge.target];
                let (sx, tx) = if edge.right {
                    (source.x + BOX_W, target.x)
                } else {
                    (source.x, target.x + BOX_W)
                };
                (
                    to_screen(sx, source.row_y(edge.from_row)),
                    to_screen(tx, target.row_y(edge.to_row)),
                    hovered == Some(edge.target),
                )
            })
            .collect();
        let viewport = state.viewport.clone();
        let accent = colors.accent;
        let muted = colors.text_muted.opacity(0.45);
        let wires = canvas(
            move |bounds, _, _| viewport.set(bounds),
            move |bounds, _, window, _| {
                for (from, to, active) in &segments {
                    let from = bounds.origin + *from;
                    let to = bounds.origin + *to;
                    let bend = ((to.x - from.x).abs() / 2.).max(px(40.));
                    let direction = if to.x >= from.x { 1. } else { -1. };
                    let mut path = PathBuilder::stroke(px(if *active { 2. } else { 1.25 }));
                    path.move_to(from);
                    path.cubic_bezier_to(
                        to,
                        point(from.x + bend * direction, from.y),
                        point(to.x - bend * direction, to.y),
                    );
                    if let Ok(path) = path.build() {
                        window.paint_path(path, if *active { accent } else { muted });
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
        let boxes = nodes.iter().enumerate().map(|(ix, node)| {
            let primary = ix == 0;
            let origin = to_screen(node.x, node.y);
            let active = hovered == Some(ix);
            let target = node.target.clone();
            let mut rows: Vec<AnyElement> = node
                .rows
                .iter()
                .map(|(name, mark)| {
                    h_flex()
                        .h(px(ROW * zoom))
                        .px(px(8. * zoom))
                        .gap(px(6. * zoom))
                        .text_size(small)
                        .child(div().flex_none().size(px(6. * zoom)).rounded_full().bg(
                            if *mark == Mark::Key {
                                colors.warning
                            } else {
                                colors.info
                            },
                        ))
                        .child(div().min_w_0().truncate().font_mono(cx).child(name.clone()))
                        .into_any_element()
                })
                .collect();
            if node.hidden > 0 {
                rows.push(
                    div()
                        .h(px(ROW * zoom))
                        .px(px(8. * zoom))
                        .text_size(small)
                        .text_color(colors.text_placeholder)
                        .child(format!("+{} more", node.hidden))
                        .into_any_element(),
                );
            }
            v_flex()
                .id(("diagram-node", ix))
                .absolute()
                .left(origin.x)
                .top(origin.y)
                .w(px(BOX_W * zoom))
                .pb(px(PAD / 2. * zoom))
                .rounded(px(6. * zoom))
                .border_1()
                .border_color(if primary || active {
                    colors.border_focused
                } else {
                    colors.border
                })
                .bg(colors.elevated)
                .overflow_hidden()
                .when(target.is_some(), |this| this.cursor_pointer())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_hover(cx.listener(move |this, hovering: &bool, _, cx| {
                    let next = hovering.then_some(ix);
                    if this.diagram.hovered != next
                        && (*hovering || this.diagram.hovered == Some(ix))
                    {
                        this.diagram.hovered = next;
                        cx.notify();
                    }
                }))
                .when_some(target, |this, target| {
                    this.on_click(move |_, window, cx| {
                        window.dispatch_action(
                            Box::new(OpenStructure {
                                connection,
                                name: target.clone(),
                            }),
                            cx,
                        )
                    })
                })
                .child(
                    h_flex()
                        .h(px(HEADER * zoom))
                        .px(px(8. * zoom))
                        .gap(px(6. * zoom))
                        .text_size(text)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .bg(if primary {
                            colors.accent_muted
                        } else {
                            colors.element
                        })
                        .border_b_1()
                        .border_color(colors.border_variant)
                        .child(div().min_w_0().truncate().child(node.title.clone())),
                )
                .children(rows)
        });

        let labels = edges
            .iter()
            .filter(|edge| hovered == Some(edge.target))
            .map(|edge| {
                let source = &nodes[0];
                let target = &nodes[edge.target];
                let (sx, tx) = if edge.right {
                    (source.x + BOX_W, target.x)
                } else {
                    (source.x, target.x + BOX_W)
                };
                let mid = to_screen(
                    (sx + tx) / 2.,
                    (source.row_y(edge.from_row) + target.row_y(edge.to_row)) / 2.,
                );
                div()
                    .absolute()
                    .left(mid.x - px(70.))
                    .top(mid.y - px(10.))
                    .w(px(140.))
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
            });

        let controls = h_flex()
            .absolute()
            .top_2()
            .right_2()
            .gap_0p5()
            .p_0p5()
            .rounded_md()
            .border_1()
            .border_color(colors.border_variant)
            .bg(colors.elevated)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                IconButton::new("diagram-zoom-out", IconName::Minus)
                    .size(ButtonSize::Compact)
                    .tooltip(t("Zoom out"))
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_center(0.8, cx))),
            )
            .child(
                div().w(px(44.)).text_center().child(
                    Label::new(format!("{:.0}%", zoom * 100.))
                        .size(LabelSize::XSmall)
                        .color(Color::Muted)
                        .mono(),
                ),
            )
            .child(
                IconButton::new("diagram-zoom-in", IconName::Plus)
                    .size(ButtonSize::Compact)
                    .tooltip(t("Zoom in"))
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_center(1.25, cx))),
            )
            .child(
                IconButton::new("diagram-fit", IconName::Maximize)
                    .size(ButtonSize::Compact)
                    .tooltip(t("Fit to view"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.diagram.fitted.set(false);
                        cx.notify();
                    })),
            );

        let hint = div().absolute().bottom_2().left_3().child(
            Label::new(t(
                "Drag to pan · Ctrl + scroll to zoom · Click a table to open it",
            ))
            .size(LabelSize::XSmall)
            .color(Color::Placeholder),
        );

        div()
            .id("fk-diagram")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(colors.editor)
            .cursor(if self.diagram.drag.is_some() {
                gpui::CursorStyle::ClosedHand
            } else {
                gpui::CursorStyle::OpenHand
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.diagram.drag = Some((event.position, this.diagram.pan.get()));
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let Some((start, pan)) = this.diagram.drag else {
                    return;
                };
                if event.pressed_button != Some(MouseButton::Left) {
                    this.diagram.drag = None;
                    cx.notify();
                    return;
                }
                this.diagram.pan.set(pan + (event.position - start));
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.diagram.drag = None;
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.diagram.drag = None;
                    cx.notify();
                }),
            )
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, _, cx| {
                let delta = event.delta.pixel_delta(px(24.));
                if event.modifiers.control || event.modifiers.platform {
                    let origin = this.diagram.viewport.get().origin;
                    let factor = (1. - f32::from(delta.y) / 400.).clamp(0.5, 1.5);
                    this.zoom_at(factor, event.position - origin, cx);
                } else {
                    let pan = this.diagram.pan.get();
                    this.diagram.pan.set(pan + delta);
                    cx.notify();
                }
                cx.stop_propagation();
            }))
            .child(wires)
            .children(boxes)
            .children(labels)
            .child(controls)
            .child(hint)
            .into_any_element()
    }
}
