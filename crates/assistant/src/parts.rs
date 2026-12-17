use std::rc::Rc;

use actions::{
    assistant::ToggleAssistantFullscreen,
    query::RunQuery,
    workspace::{InsertSql, OpenAiSettings, OpenSql},
};
use domain::{ConnectionId, QueryLanguage, ToolOutput, ToolStatus};
use gpui::{Action, Stateful, WeakEntity};
use syntax::styled_line;
use ui::prelude::*;

use crate::{
    markdown,
    ops::copy,
    panel::{AssistantPanel, ellipsis},
    thread::{
        CodePart, ErrorKind, ErrorPart, Lines, OutputView, Part, TableView, ThinkingPart, ToolPart,
        format_duration,
    },
    tools::tool_icon,
};

const CODE_LINE_HEIGHT: f32 = 18.;
const SCROLL_LINE_HEIGHT: f32 = 19.;
pub(crate) const OPEN_IN_EDITOR: &str = "Open in editor";
pub(crate) const OPEN_ICON: IconName = IconName::FilePlus;

pub(crate) fn is_query_language(language: &str) -> bool {
    const SQL_DIALECTS: [&str; 7] = [
        "postgresql",
        "postgres",
        "pgsql",
        "mysql",
        "sqlite",
        "tsql",
        "plsql",
    ];
    if SQL_DIALECTS
        .iter()
        .any(|dialect| dialect.eq_ignore_ascii_case(language))
    {
        return true;
    }
    [
        QueryLanguage::Sql,
        QueryLanguage::MongoQuery,
        QueryLanguage::RedisCommands,
        QueryLanguage::Cql,
    ]
    .iter()
    .any(|query| query.label().eq_ignore_ascii_case(language))
}

fn axis_locked(mut element: Stateful<Div>) -> Stateful<Div> {
    element.style().restrict_scroll_to_axis = Some(true);
    element
}

fn wrapped_code(id: ElementId, lines: Lines, max_height: Pixels, cx: &App) -> Stateful<Div> {
    let colors = cx.theme().colors;
    let syntax = cx.theme().syntax;
    let line_height = ui::mono_scaled(CODE_LINE_HEIGHT, cx);
    div()
        .id(id)
        .w_full()
        .max_h(max_height)
        .overflow_y_scroll()
        .px_3()
        .py_2()
        .rounded_md()
        .border_1()
        .border_color(colors.border_variant)
        .bg(colors.code_block)
        .font_mono(cx)
        .text_size(ui::mono_scaled(12., cx))
        .line_height(line_height)
        .child(v_flex().w_full().children(lines.iter().map(|line| {
            div()
                .w_full()
                .min_h(line_height)
                .text_color(syntax.identifier)
                .child(styled_line(line, &syntax))
        })))
}

fn scrolling_code(
    id: ElementId,
    scroll_id: ElementId,
    lines: Lines,
    max_height: Pixels,
    cx: &App,
) -> Stateful<Div> {
    let syntax = cx.theme().syntax;
    let line_height = ui::mono_scaled(SCROLL_LINE_HEIGHT, cx);
    div()
        .id(id)
        .w_full()
        .max_h(max_height)
        .overflow_y_scroll()
        .font_mono(cx)
        .text_size(ui::mono_scaled(12.5, cx))
        .line_height(line_height)
        .child(
            axis_locked(
                h_flex()
                    .id(scroll_id)
                    .w_full()
                    .items_start()
                    .overflow_x_scroll(),
            )
            .child(
                v_flex()
                    .flex_none()
                    .pr_3()
                    .children(lines.iter().map(|line| {
                        div()
                            .h(line_height)
                            .whitespace_nowrap()
                            .text_color(syntax.identifier)
                            .child(styled_line(line, &syntax))
                    })),
            ),
        )
}

const MINI_GRID_ROWS: usize = 8;

#[derive(Clone)]
pub(crate) struct PartCx {
    pub panel: WeakEntity<AssistantPanel>,
    pub message: u32,
    pub connection: Option<ConnectionId>,
    pub zoomed: bool,
}

pub(crate) fn open_sql(
    connection: Option<ConnectionId>,
    sql: SharedString,
    run: bool,
    zoomed: bool,
    window: &mut Window,
    cx: &mut App,
) {
    if zoomed {
        window.dispatch_action(ToggleAssistantFullscreen.boxed_clone(), cx);
    }
    window.dispatch_action(
        Box::new(OpenSql {
            connection,
            title: SharedString::from(t("Cryo AI query")),
            sql,
        }),
        cx,
    );
    if run {
        window.dispatch_action(RunQuery.boxed_clone(), cx);
    }
}

pub(crate) fn insert_into_editor(
    connection: Option<ConnectionId>,
    sql: SharedString,
    zoomed: bool,
    window: &mut Window,
    cx: &mut App,
) {
    if zoomed {
        window.dispatch_action(ToggleAssistantFullscreen.boxed_clone(), cx);
    }
    window.dispatch_action(Box::new(InsertSql { connection, sql }), cx);
}

pub(crate) fn render_part(part: &Part, ix: usize, pcx: &PartCx, cx: &App) -> AnyElement {
    match part {
        Part::Text(rich) => markdown::render_blocks(&rich.blocks, cx).into_any_element(),
        Part::Code(code) => code_card(code, ix, pcx, cx).into_any_element(),
        Part::Thinking(thinking) => thinking_block(thinking, ix, pcx, cx).into_any_element(),
        Part::Tool(tool) => tool_card(tool, ix, pcx, cx).into_any_element(),
        Part::Error(error) => error_card(error, ix, pcx, cx).into_any_element(),
    }
}

fn error_card(error: &ErrorPart, ix: usize, pcx: &PartCx, cx: &App) -> impl IntoElement + use<> {
    let colors = cx.theme().colors;
    let message = pcx.message;
    let retry = pcx.panel.clone();
    let copy_text = error.message.clone();
    let action = match error.kind {
        ErrorKind::Settings => Button::new(part_id("error-settings", pcx, ix), t("Open settings"))
            .icon(IconName::Settings)
            .style(ButtonStyle::Outlined)
            .size(ButtonSize::Compact)
            .on_click(|_, window, cx| window.dispatch_action(OpenAiSettings.boxed_clone(), cx))
            .into_any_element(),
        ErrorKind::Retry => Button::new(part_id("error-retry", pcx, ix), t("Retry"))
            .icon(IconName::RotateCcw)
            .style(ButtonStyle::Outlined)
            .size(ButtonSize::Compact)
            .on_click(move |_, _, cx| {
                retry.update(cx, |this, cx| this.retry(message, cx)).ok();
            })
            .into_any_element(),
    };
    h_flex()
        .id(part_id("error-card", pcx, ix))
        .w_full()
        .items_start()
        .gap_2()
        .px_2p5()
        .py_2()
        .rounded_md()
        .border_1()
        .border_color(colors.danger.opacity(0.4))
        .bg(colors.danger.opacity(0.08))
        .context_menu(move |menu, _, _| {
            let text = copy_text.clone();
            menu.entry(t("Copy error"), Some(IconName::Copy), move |_, cx| {
                copy(text.to_string(), cx)
            })
        })
        .child(
            div().mt(px(2.)).child(
                Icon::new(IconName::AlertCircle)
                    .size(IconSize::Small)
                    .color(Color::Danger),
            ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(rems_from_px(12.5))
                .line_height(rems_from_px(18.))
                .text_color(colors.text)
                .child(error.message.clone()),
        )
        .child(div().flex_none().child(action))
}

fn part_id(prefix: &'static str, pcx: &PartCx, ix: usize) -> ElementId {
    ElementId::Name(format!("{prefix}-{}-{ix}", pcx.message).into())
}

fn code_card(code: &CodePart, ix: usize, pcx: &PartCx, cx: &App) -> impl IntoElement + use<> {
    let colors = cx.theme().colors;
    let sql: SharedString = code.code.to_string().into();
    let runnable = is_query_language(&code.language);
    let copy_text = sql.clone();
    let insert_sql = sql.clone();
    let run_sql = sql.clone();
    let connection = pcx.connection;
    let zoomed = pcx.zoomed;
    let menu_sql = sql.clone();
    let editor_sql = sql.clone();

    v_flex()
        .id(part_id("code-card", pcx, ix))
        .w_full()
        .rounded_md()
        .border_1()
        .border_color(colors.border_variant)
        .bg(colors.code_block)
        .overflow_hidden()
        .context_menu(move |menu, _, _| {
            let copy_sql = menu_sql.clone();
            let open = menu_sql.clone();
            let run = menu_sql.clone();
            let insert = menu_sql.clone();
            let menu = menu
                .entry(t("Copy code"), Some(IconName::Copy), move |_, cx| {
                    copy(copy_sql.to_string(), cx)
                })
                .entry(
                    t("Insert into editor"),
                    Some(IconName::CornerDownLeft),
                    move |window, cx| {
                        insert_into_editor(connection, insert.clone(), zoomed, window, cx)
                    },
                )
                .entry(t(OPEN_IN_EDITOR), Some(OPEN_ICON), move |window, cx| {
                    open_sql(connection, open.clone(), false, zoomed, window, cx)
                });
            if runnable {
                menu.entry(
                    t("Run in editor"),
                    Some(IconName::Play),
                    move |window, cx| open_sql(connection, run.clone(), true, zoomed, window, cx),
                )
            } else {
                menu
            }
        })
        .child(
            h_flex()
                .h(rems_from_px(30.))
                .px_2()
                .gap_1()
                .border_b_1()
                .border_color(colors.border_variant)
                .child(
                    Icon::new(IconName::FileCode)
                        .size(IconSize::XSmall)
                        .color(Color::Muted),
                )
                .child(
                    Label::new(code.language.to_uppercase())
                        .size(LabelSize::XSmall)
                        .color(Color::Muted)
                        .mono(),
                )
                .child(div().flex_1())
                .child(
                    IconButton::new(part_id("code-copy", pcx, ix), IconName::Copy)
                        .size(ButtonSize::Compact)
                        .tooltip(t("Copy code"))
                        .on_click(move |_, _, cx| copy(copy_text.to_string(), cx)),
                )
                .child(
                    Button::new(part_id("code-insert", pcx, ix), t("Insert"))
                        .icon(IconName::CornerDownLeft)
                        .style(ButtonStyle::Ghost)
                        .size(ButtonSize::Compact)
                        .tooltip(t("Insert at the cursor of the active editor"))
                        .on_click(move |_, window, cx| {
                            insert_into_editor(connection, editor_sql.clone(), zoomed, window, cx)
                        }),
                )
                .child(
                    Button::new(part_id("code-open", pcx, ix), t("Open"))
                        .icon(OPEN_ICON)
                        .style(ButtonStyle::Ghost)
                        .size(ButtonSize::Compact)
                        .tooltip(t("Open in a new editor tab"))
                        .on_click(move |_, window, cx| {
                            open_sql(connection, insert_sql.clone(), false, zoomed, window, cx)
                        }),
                )
                .when(runnable, |this| {
                    this.child(
                        Button::new(part_id("code-run", pcx, ix), t("Run"))
                            .icon(IconName::Play)
                            .style(ButtonStyle::Subtle)
                            .size(ButtonSize::Compact)
                            .tooltip(t("Open in a new editor tab and run"))
                            .on_click(move |_, window, cx| {
                                open_sql(connection, run_sql.clone(), true, zoomed, window, cx)
                            }),
                    )
                }),
        )
        .child(div().px_3().py_2().child(scrolling_code(
            part_id("code-body", pcx, ix),
            part_id("code-body-x", pcx, ix),
            code.lines.clone(),
            px(320.),
            cx,
        )))
}

fn thinking_block(
    thinking: &ThinkingPart,
    ix: usize,
    pcx: &PartCx,
    cx: &App,
) -> impl IntoElement + use<> {
    let colors = cx.theme().colors;
    let panel = pcx.panel.clone();
    let message = pcx.message;
    let active = thinking.is_active();
    let label = match thinking.duration_ms {
        _ if active => SharedString::from(t("Thinking…")),
        Some(ms) => SharedString::from(ui::tf("Thought for {}", &[&format_duration(ms)])),
        None => SharedString::from(t("Reasoning")),
    };
    let expanded = thinking.expanded && !thinking.text.is_empty();
    let menu_text = thinking.text.clone();
    let menu_panel = pcx.panel.clone();

    v_flex()
        .w_full()
        .gap_1()
        .child(
            h_flex()
                .id(part_id("thinking", pcx, ix))
                .gap_1p5()
                .cursor_pointer()
                .text_color(colors.text_muted)
                .hover(|style| style.text_color(colors.text))
                .child(if active {
                    Spinner::new()
                        .id(part_id("thinking-spinner", pcx, ix))
                        .size(IconSize::XSmall)
                        .into_any_element()
                } else {
                    Icon::new(IconName::Brain)
                        .size(IconSize::XSmall)
                        .color(Color::Muted)
                        .into_any_element()
                })
                .child(Label::new(label).size(LabelSize::Small).color(Color::Muted))
                .child(
                    Icon::new(if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .size(IconSize::XSmall)
                    .color(Color::Placeholder),
                )
                .on_click(move |_, _, cx| {
                    panel
                        .update(cx, |this, cx| this.toggle_part(message, ix, cx))
                        .ok();
                })
                .context_menu(move |menu, _, _| {
                    let text = menu_text.clone();
                    let panel = menu_panel.clone();
                    menu.entry(
                        if expanded { t("Collapse") } else { t("Expand") },
                        Some(if expanded {
                            IconName::ChevronUp
                        } else {
                            IconName::ChevronDown
                        }),
                        move |_, cx| {
                            panel
                                .update(cx, |this, cx| this.toggle_part(message, ix, cx))
                                .ok();
                        },
                    )
                    .entry(
                        t("Copy reasoning"),
                        Some(IconName::Copy),
                        move |_, cx| copy(text.to_string(), cx),
                    )
                }),
        )
        .when(expanded, |this| {
            this.child(
                div()
                    .ml_1()
                    .pl_3()
                    .border_l_2()
                    .border_color(colors.border)
                    .text_size(rems_from_px(12.))
                    .line_height(rems_from_px(18.))
                    .italic()
                    .text_color(colors.text_muted)
                    .child(thinking.text.clone()),
            )
        })
}

fn csv_field(value: &str) -> String {
    if value.contains([',', '"', '\n']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

fn delimited<T: AsRef<str>>(columns: &[T], rows: &[Vec<T>], csv: bool) -> String {
    let line = |cells: &[T]| {
        cells
            .iter()
            .map(|cell| {
                if csv {
                    csv_field(cell.as_ref())
                } else {
                    cell.as_ref().to_string()
                }
            })
            .collect::<Vec<_>>()
            .join(if csv { "," } else { "\t" })
    };
    std::iter::once(line(columns))
        .chain(rows.iter().map(|row| line(row)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn output_text(output: &ToolOutput) -> String {
    match output {
        ToolOutput::Text(text) | ToolOutput::Sql(text) => text.to_string(),
        ToolOutput::Table { columns, rows } => delimited(columns, rows, false),
        ToolOutput::Chart(chart) => results::chart_text(chart),
    }
}

fn tool_card(tool: &ToolPart, ix: usize, pcx: &PartCx, cx: &App) -> impl IntoElement + use<> {
    let colors = cx.theme().colors;
    let status = tool.call.status;
    let (status_icon, status_color) = domain_ui::tool_status_icon(status);
    let awaiting = status == ToolStatus::AwaitingApproval;
    let expanded = tool.expanded || awaiting;
    let tool_id = tool.call.id;
    let message = pcx.message;
    let toggle_panel = pcx.panel.clone();
    let border = if awaiting {
        colors.warning.opacity(0.5)
    } else {
        colors.border_variant
    };

    let status_element = if status == ToolStatus::Running {
        Spinner::new()
            .id(part_id("tool-spinner", pcx, ix))
            .size(IconSize::Small)
            .color(Color::Accent)
            .into_any_element()
    } else {
        Icon::new(status_icon)
            .size(IconSize::Small)
            .color(status_color)
            .into_any_element()
    };

    let menu_panel = pcx.panel.clone();
    let menu_arguments = tool.call.arguments.clone();
    let menu_output = tool.call.output.as_ref().map(output_text);
    let menu_sql = match &tool.call.output {
        Some(ToolOutput::Sql(sql)) => Some(SharedString::from(sql.to_string())),
        _ => None,
    };
    let connection = pcx.connection;
    let zoomed = pcx.zoomed;

    let header = h_flex()
        .id(part_id("tool-header", pcx, ix))
        .h(rems_from_px(34.))
        .px_2()
        .gap_2()
        .cursor_pointer()
        .hover(|style| style.bg(colors.element_hover))
        .child(
            Icon::new(if expanded {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .size(IconSize::XSmall)
            .color(Color::Placeholder),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(rems_from_px(20.))
                .rounded(px(5.))
                .bg(colors.element)
                .child(
                    Icon::new(tool_icon(&tool.call.tool, tool.category))
                        .size(IconSize::XSmall)
                        .color(Color::Muted),
                ),
        )
        .child(
            ellipsis(tool.call.title.to_string())
                .flex_1()
                .text_size(LabelSize::Small.px())
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.text),
        )
        .child(
            ellipsis(tool.call.tool.to_string())
                .flex_shrink()
                .max_w(px(160.))
                .font_mono(cx)
                .text_size(LabelSize::XSmall.px())
                .text_color(colors.text_placeholder),
        )
        .children(tool.call.duration_ms.map(|ms| {
            div().flex_none().child(
                Label::new(format_duration(ms))
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
            )
        }))
        .child(div().flex_none().child(status_element))
        .on_click(move |_, _, cx| {
            toggle_panel
                .update(cx, |this, cx| this.toggle_part(message, ix, cx))
                .ok();
        });

    let approval = awaiting.then(|| {
        let approve = pcx.panel.clone();
        let reject = pcx.panel.clone();
        h_flex()
            .px_2()
            .py_1p5()
            .gap_2()
            .bg(colors.warning.opacity(0.08))
            .border_t_1()
            .border_color(colors.warning.opacity(0.3))
            .child(
                Icon::new(IconName::Shield)
                    .size(IconSize::Small)
                    .color(Color::Warning),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(rems_from_px(11.))
                    .line_height(rems_from_px(15.))
                    .text_color(colors.text_muted)
                    .child(approval_text(&tool.call.tool)),
            )
            .child(
                Button::new(part_id("tool-reject", pcx, ix), t("Reject"))
                    .style(ButtonStyle::Outlined)
                    .size(ButtonSize::Compact)
                    .on_click(move |_, _, cx| {
                        reject
                            .update(cx, |this, cx| {
                                this.resolve_approval(message, tool_id, false, cx)
                            })
                            .ok();
                    }),
            )
            .child(
                Button::new(part_id("tool-approve", pcx, ix), t("Approve"))
                    .icon(IconName::Check)
                    .style(ButtonStyle::Filled)
                    .size(ButtonSize::Compact)
                    .on_click(move |_, _, cx| {
                        approve
                            .update(cx, |this, cx| {
                                this.resolve_approval(message, tool_id, true, cx)
                            })
                            .ok();
                    }),
            )
    });

    let body = expanded.then(|| {
        v_flex()
            .px_2()
            .pb_2()
            .pt_1()
            .gap_1p5()
            .border_t_1()
            .border_color(colors.border_variant)
            .child(section_label(t("Arguments")))
            .child(wrapped_code(
                part_id("tool-args", pcx, ix),
                tool.arguments.clone(),
                px(160.),
                cx,
            ))
            .when_some(tool.output.as_ref(), |this, output| {
                this.child(section_label(t("Output")))
                    .child(render_output(output, ix, pcx, cx))
            })
    });

    v_flex()
        .id(part_id("tool-card", pcx, ix))
        .w_full()
        .rounded_md()
        .border_1()
        .border_color(border)
        .bg(colors.surface)
        .overflow_hidden()
        .context_menu(move |menu, _, _| {
            let panel = menu_panel.clone();
            let arguments = menu_arguments.clone();
            let menu = menu
                .header(t("Tool call"))
                .entry(
                    if expanded { t("Collapse") } else { t("Expand") },
                    Some(if expanded {
                        IconName::ChevronUp
                    } else {
                        IconName::ChevronDown
                    }),
                    move |_, cx| {
                        panel
                            .update(cx, |this, cx| this.toggle_part(message, ix, cx))
                            .ok();
                    },
                )
                .entry(t("Copy arguments"), Some(IconName::Braces), move |_, cx| {
                    copy(arguments.to_string(), cx)
                });
            let menu = match menu_output.clone() {
                Some(output) => menu.entry(t("Copy output"), Some(IconName::Copy), move |_, cx| {
                    copy(output.clone(), cx)
                }),
                None => menu.item(ContextMenuItem::new(t("Copy output")).disabled(true)),
            };
            match menu_sql.clone() {
                Some(sql) => {
                    menu.separator()
                        .entry(t(OPEN_IN_EDITOR), Some(OPEN_ICON), move |window, cx| {
                            open_sql(connection, sql.clone(), false, zoomed, window, cx)
                        })
                }
                None => menu,
            }
        })
        .child(header)
        .children(body)
        .children(approval)
}

fn approval_text(tool: &str) -> &'static str {
    match tool {
        "create_index" => t("Creates an index on the table. Approve to run it."),
        "explain_query" => t("EXPLAIN ANALYZE executes the statement. Approve to run it."),
        _ => t("Changes the database. Review the SQL, then approve to run it."),
    }
}

fn section_label(text: &'static str) -> impl IntoElement {
    Label::new(text)
        .size(LabelSize::XSmall)
        .color(Color::Placeholder)
        .medium()
}

fn render_output(output: &OutputView, ix: usize, pcx: &PartCx, cx: &App) -> AnyElement {
    match output {
        OutputView::Text(text) => div()
            .w_full()
            .px_2()
            .py_1p5()
            .rounded_md()
            .bg(cx.theme().colors.code_block)
            .font_mono(cx)
            .text_size(rems_from_px(12.))
            .line_height(rems_from_px(18.))
            .text_color(cx.theme().colors.text_muted)
            .child(text.clone())
            .into_any_element(),
        OutputView::Sql(lines) => {
            wrapped_code(part_id("tool-sql", pcx, ix), lines.clone(), px(240.), cx)
                .into_any_element()
        }
        OutputView::Table(table) => mini_grid(table.clone(), ix, pcx, cx).into_any_element(),
        OutputView::Chart(chart) => results::render_chart(chart.clone(), cx),
    }
}

fn mini_grid(table: Rc<TableView>, ix: usize, pcx: &PartCx, cx: &App) -> impl IntoElement + use<> {
    let colors = cx.theme().colors;
    let columns = table.columns.len().max(1);
    let width = px((columns as f32 * 120.).max(240.));
    let hidden = table.rows.len().saturating_sub(MINI_GRID_ROWS);
    let menu_table = table.clone();

    let cell = |text: SharedString| div().flex_1().min_w(px(80.)).px_2().ellipsis().child(text);

    let header = h_flex()
        .w_full()
        .h(rems_from_px(24.))
        .bg(colors.grid_header)
        .border_b_1()
        .border_color(colors.grid_border)
        .text_color(colors.text_muted)
        .font_weight(FontWeight::MEDIUM)
        .children(table.columns.iter().map(|column| cell(column.clone())));

    let rows = table
        .rows
        .iter()
        .take(MINI_GRID_ROWS)
        .enumerate()
        .map(|(row_ix, row)| {
            h_flex()
                .w_full()
                .h(rems_from_px(22.))
                .when(row_ix % 2 == 1, |this| this.bg(colors.grid_row_alt))
                .hover(|style| style.bg(colors.grid_row_hover))
                .children(row.iter().map(|value| cell(value.clone())))
        });

    v_flex()
        .w_full()
        .gap_1()
        .child(
            axis_locked(div().id(part_id("mini-grid", pcx, ix)))
                .w_full()
                .overflow_x_scroll()
                .rounded_md()
                .border_1()
                .border_color(colors.grid_border)
                .font_mono(cx)
                .text_size(rems_from_px(11.5))
                .text_color(colors.text)
                .context_menu(move |menu, _, _| {
                    let tsv = delimited(&menu_table.columns, &menu_table.rows, false);
                    let csv = delimited(&menu_table.columns, &menu_table.rows, true);
                    let header = menu_table.columns.join(", ");
                    menu.header(ui::tf("{} rows", &[&menu_table.rows.len()]))
                        .entry(t("Copy as TSV"), Some(IconName::Copy), move |_, cx| {
                            copy(tsv.clone(), cx)
                        })
                        .entry(t("Copy as CSV"), Some(IconName::FileText), move |_, cx| {
                            copy(csv.clone(), cx)
                        })
                        .entry(
                            t("Copy column names"),
                            Some(IconName::Columns),
                            move |_, cx| copy(header.clone(), cx),
                        )
                })
                .child(v_flex().min_w(width).child(header).children(rows)),
        )
        .when(hidden > 0, |this| {
            this.child(
                Label::new(ui::tf("{} more rows", &[&hidden]))
                    .size(LabelSize::XSmall)
                    .color(Color::Placeholder),
            )
        })
}
