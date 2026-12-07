use domain::{ResultSet, Value};
use engine::sql_tokens::{TokenKind, tokens};
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span, Text},
    widgets::{
        Block, BorderType, Borders, Cell, Clear, List, ListItem, Paragraph, Row, Table, Tabs, Wrap,
    },
};

use crate::tui::{
    app::kind_icon,
    state::{App, FORM_DRIVERS, FORM_FIELDS, Mode, Output, Pane, PickerKind, Screen},
};

const ACCENT: Color = Color::Rgb(94, 186, 255);
const MUTED: Color = Color::Rgb(120, 130, 145);
const SELECTED: Color = Color::Rgb(40, 52, 70);
const COLUMN_MAX: usize = 40;

fn block(title: impl Into<String>, focused: bool) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(if focused { ACCENT } else { MUTED }))
        .title(Span::styled(
            format!(" {} ", title.into()),
            Style::default()
                .fg(if focused { ACCENT } else { MUTED })
                .add_modifier(Modifier::BOLD),
        ))
}

pub fn draw(frame: &mut Frame<'_>, app: &mut App) {
    let root = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(5),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(frame.area());
    match app.screen {
        Screen::Connections => connections(frame, root[0], app),
        Screen::Workspace => workspace(frame, root[0], app),
    }
    bottom_line(frame, root[1], app);
    status_line(frame, root[2], app);
    match app.mode {
        Mode::Help => help(frame),
        Mode::Picker => picker(frame, app),
        Mode::Form => form(frame, app),
        Mode::Cell => cell(frame, app),
        Mode::Ask => ask(frame, app),
        _ => {}
    }
}

fn connections(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(45), Constraint::Percentage(55)])
        .split(area);
    let visible = app.visible_connections();
    let items: Vec<ListItem> = visible
        .iter()
        .map(|connection| {
            let mut spans = vec![
                Span::styled(
                    if connection.favorite { "★ " } else { "  " },
                    Style::default().fg(Color::Yellow),
                ),
                Span::raw(connection.name.clone()),
                Span::styled(
                    format!("  {}", connection.driver),
                    Style::default().fg(MUTED),
                ),
            ];
            if connection.environment == "production" {
                spans.push(Span::styled("  prod", Style::default().fg(Color::LightRed)));
            }
            ListItem::new(Line::from(spans))
        })
        .collect();
    let title = if app.connection_filter.is_empty() {
        String::from("Connections")
    } else {
        format!("Connections · /{}", app.connection_filter)
    };
    let empty = items.is_empty();
    let list = List::new(items)
        .block(block(title, true))
        .highlight_style(Style::default().bg(SELECTED).add_modifier(Modifier::BOLD))
        .highlight_symbol("› ");
    frame.render_stateful_widget(list, columns[0], &mut app.connection_state);
    if empty {
        let hint = Paragraph::new("No saved connections.\n\nPress n to add one, or start with\ncryo tui --url … / --file …")
            .style(Style::default().fg(MUTED));
        frame.render_widget(hint, inset(columns[0]));
    }
    let detail = app
        .connection_state
        .selected()
        .and_then(|ix| app.visible_connections().get(ix).copied().cloned());
    let mut lines = vec![
        Line::from(Span::styled(
            "Cryo",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            "Pick a connection to open.",
            Style::default().fg(MUTED),
        )),
        Line::from(""),
    ];
    if let Some(connection) = detail {
        let mut field = |label: &str, value: String| {
            if !value.is_empty() {
                lines.push(Line::from(vec![
                    Span::styled(format!("{label:<10}"), Style::default().fg(MUTED)),
                    Span::raw(value),
                ]));
            }
        };
        field("Name", connection.name.clone());
        field("Driver", connection.driver.clone());
        field(
            "Where",
            if connection.file.is_empty() {
                match connection.port {
                    Some(port) => format!("{}:{port}", connection.host),
                    None => connection.host.clone(),
                }
            } else {
                connection.file.clone()
            },
        );
        field("User", connection.user.clone());
        field("Database", connection.database.clone());
        field("Env", connection.environment.clone());
        if connection.read_only {
            field("Mode", String::from("read-only"));
        }
    }
    let side = Paragraph::new(lines)
        .block(block("Details", false))
        .wrap(Wrap { trim: false });
    frame.render_widget(side, columns[1]);
}

fn inset(area: Rect) -> Rect {
    Rect {
        x: area.x + 2,
        y: area.y + 2,
        width: area.width.saturating_sub(4),
        height: area.height.saturating_sub(3),
    }
}

fn workspace(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(24), Constraint::Percentage(76)])
        .split(area);
    let right = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(38), Constraint::Percentage(62)])
        .split(columns[1]);
    explorer(frame, columns[0], app);
    editor(frame, right[0], app);
    results(frame, right[1], app);
}

fn explorer(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let items: Vec<ListItem> = app
        .tree
        .iter()
        .map(|row| {
            let arrow = if row.expandable {
                if app.expanded.contains(&row.key) {
                    "▾ "
                } else {
                    "▸ "
                }
            } else {
                "  "
            };
            let mut spans = vec![
                Span::raw("  ".repeat(row.depth)),
                Span::styled(arrow, Style::default().fg(MUTED)),
                Span::styled(
                    format!("{} ", kind_icon(row.kind)),
                    Style::default().fg(ACCENT),
                ),
                Span::raw(row.label.clone()),
            ];
            if let Some(detail) = &row.detail {
                spans.push(Span::styled(
                    format!(" {detail}"),
                    Style::default().fg(MUTED),
                ));
            }
            ListItem::new(Line::from(spans))
        })
        .collect();
    let label = app
        .target
        .as_ref()
        .map(|target| target.label.clone())
        .unwrap_or_default();
    let title = if app.tree_filter.is_empty() {
        label
    } else {
        format!("{label} · /{}", app.tree_filter)
    };
    let list = List::new(items)
        .block(block(title, app.pane == Pane::Explorer))
        .highlight_style(Style::default().bg(SELECTED).add_modifier(Modifier::BOLD));
    frame.render_stateful_widget(list, area, &mut app.tree_state);
}

fn editor(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let focused = app.pane == Pane::Editor;
    let title = if focused && app.mode == Mode::Insert {
        "Query · Esc to stop editing · F5 runs"
    } else {
        "Query · i edits · Enter or F5 runs"
    };
    if focused && app.mode == Mode::Insert {
        app.editor.set_block(block(title, true));
        app.editor
            .set_cursor_style(Style::default().add_modifier(Modifier::REVERSED));
        frame.render_widget(&app.editor, area);
        return;
    }
    let lines: Vec<Line> = app
        .editor
        .lines()
        .iter()
        .map(|line| highlighted(line))
        .collect();
    let paragraph = Paragraph::new(Text::from(lines)).block(block(title, focused));
    frame.render_widget(paragraph, area);
}

fn highlighted(line: &str) -> Line<'static> {
    let mut spans = Vec::new();
    let mut at = 0;
    for (range, kind) in tokens(line) {
        if range.start > at {
            spans.push(Span::raw(line[at..range.start].to_string()));
        }
        let style = match kind {
            TokenKind::Keyword => Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            TokenKind::Function => Style::default().fg(Color::Cyan),
            TokenKind::Type => Style::default().fg(Color::Magenta),
            TokenKind::String => Style::default().fg(Color::Green),
            TokenKind::Number | TokenKind::Constant => Style::default().fg(Color::Yellow),
            TokenKind::Comment => Style::default().fg(MUTED).add_modifier(Modifier::ITALIC),
            TokenKind::Operator | TokenKind::Punctuation => Style::default(),
        };
        spans.push(Span::styled(line[range.clone()].to_string(), style));
        at = range.end;
    }
    if at < line.len() {
        spans.push(Span::raw(line[at..].to_string()));
    }
    Line::from(spans)
}

fn cell_text(value: &Value) -> String {
    let text = crate::output::plain(value);
    let flat: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    if flat.chars().count() > COLUMN_MAX {
        let mut cut: String = flat.chars().take(COLUMN_MAX - 1).collect();
        cut.push('…');
        cut
    } else {
        flat
    }
}

fn results(frame: &mut Frame<'_>, area: Rect, app: &mut App) {
    let focused = app.pane == Pane::Results;
    if app.results.is_empty() {
        let hint = Paragraph::new(
            "Results show up here.\n\nEnter on a table previews it, d describes it.",
        )
        .style(Style::default().fg(MUTED))
        .block(block("Results", focused));
        frame.render_widget(hint, area);
        return;
    }
    let outer = block("Results · [ ] switch · v value · y copy", focused);
    let inner = outer.inner(area);
    frame.render_widget(outer, area);
    let parts = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(1)])
        .split(inner);
    let titles: Vec<Line> = app
        .results
        .iter()
        .map(|tab| Line::from(tab.title.clone()))
        .collect();
    frame.render_widget(
        Tabs::new(titles)
            .select(app.result_ix)
            .highlight_style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))
            .style(Style::default().fg(MUTED)),
        parts[0],
    );
    let Some(tab) = app.results.get(app.result_ix) else {
        return;
    };
    match &tab.output {
        Output::Message(text) => {
            frame.render_widget(Paragraph::new(text.clone()), parts[1]);
        }
        Output::Error(text) => {
            frame.render_widget(
                Paragraph::new(text.clone())
                    .style(Style::default().fg(Color::LightRed))
                    .wrap(Wrap { trim: false }),
                parts[1],
            );
        }
        Output::Rows(rows) => {
            let rows = rows.clone();
            let count = rows.columns().len();
            if app.column >= count {
                app.column = count.saturating_sub(1);
            }
            let sample = rows.row_count().min(200);
            let widths: Vec<usize> = (0..count)
                .map(|column| {
                    let header = rows.columns()[column].name.chars().count();
                    (0..sample)
                        .map(|row| cell_text(&rows.value(row, column)).chars().count())
                        .max()
                        .unwrap_or(0)
                        .max(header)
                        .clamp(3, COLUMN_MAX)
                })
                .collect();
            if app.column < app.column_offset {
                app.column_offset = app.column;
            }
            let available = parts[1].width as usize;
            loop {
                let used: usize = widths[app.column_offset
                    ..=app
                        .column
                        .min(count.saturating_sub(1))
                        .max(app.column_offset)]
                    .iter()
                    .map(|width| width + 1)
                    .sum();
                if used <= available || app.column_offset >= app.column {
                    break;
                }
                app.column_offset += 1;
            }
            let mut shown = Vec::new();
            let mut used = 0;
            for (column, width) in widths.iter().enumerate().skip(app.column_offset) {
                if used + width > available && !shown.is_empty() {
                    break;
                }
                used += width + 1;
                shown.push(column);
            }
            let header = Row::new(shown.iter().map(|column| {
                Cell::from(rows.columns()[*column].name.to_string())
                    .style(Style::default().fg(ACCENT).bold())
            }));
            let selected = app.grid.selected();
            let body = (0..rows.row_count()).map(|row| {
                Row::new(shown.iter().map(|column| {
                    let value = rows.value(row, *column);
                    let mut style = match value {
                        Value::Null => Style::default().fg(MUTED),
                        Value::Int(_) | Value::Float(_) => Style::default().fg(Color::Yellow),
                        _ => Style::default(),
                    };
                    if selected == Some(row) {
                        style = if *column == app.column {
                            Style::default()
                                .bg(ACCENT)
                                .fg(Color::Black)
                                .add_modifier(Modifier::BOLD)
                        } else {
                            style.bg(SELECTED)
                        };
                    }
                    Cell::from(cell_text(&value)).style(style)
                }))
            });
            let table = Table::new(
                body,
                shown
                    .iter()
                    .map(|column| Constraint::Length(widths[*column] as u16)),
            )
            .header(header)
            .column_spacing(1);
            frame.render_stateful_widget(table, parts[1], &mut app.grid);
        }
    }
}

fn bottom_line(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let text = match app.mode {
        Mode::Command => format!(":{}", app.prompt.lines().join("")),
        Mode::Filter => format!("/{}", app.prompt.lines().join("")),
        _ => String::new(),
    };
    if !text.is_empty() {
        frame.render_widget(Paragraph::new(format!("{text}▏")), area);
        return;
    }
    let keys = match (app.screen, app.pane) {
        (Screen::Connections, _) => "j/k move · Enter connect · n new · / filter · ? help · q quit",
        (_, Pane::Explorer) => {
            "j/k move · l/h open/close · Enter preview · d describe · / filter · r refresh · Tab next pane"
        }
        (_, Pane::Editor) => {
            "i edit · Enter/F5 run · : commands · Ctrl+A ask Cryo AI · Tab next pane"
        }
        (_, Pane::Results) => {
            "hjkl move · v value · y copy cell · Y copy row · [ ] results · Tab next pane"
        }
    };
    frame.render_widget(Paragraph::new(keys).style(Style::default().fg(MUTED)), area);
}

fn status_line(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let spinner = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    let mode = Span::styled(
        format!(" {} ", app.mode.label()),
        Style::default()
            .bg(ACCENT)
            .fg(Color::Black)
            .add_modifier(Modifier::BOLD),
    );
    let running = app.running.as_ref().map(|running| {
        format!(
            " {} {} {:.1}s ",
            spinner[(app.tick as usize) % spinner.len()],
            running.label,
            running.started.elapsed().as_secs_f32()
        )
    });
    let line = Line::from(vec![
        mode,
        Span::raw(" "),
        Span::styled(
            running.unwrap_or_default(),
            Style::default().fg(Color::Yellow),
        ),
        Span::raw(app.status.clone()),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

fn centered(width: u16, height: u16, area: Rect) -> Rect {
    let width = width.min(area.width.saturating_sub(2));
    let height = height.min(area.height.saturating_sub(2));
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

fn help(frame: &mut Frame<'_>) {
    let area = centered(78, 30, frame.area());
    let rows = [
        ("Anywhere", ""),
        ("Tab / Shift+Tab", "next / previous pane"),
        ("Ctrl+W h j k l", "move to a pane"),
        (":", "command line"),
        ("Ctrl+C", "cancel a running query"),
        ("?", "this help · q quits"),
        ("Explorer", ""),
        ("j k · g G", "move · top / bottom"),
        ("l h · Space", "open / close"),
        ("Enter · d", "preview rows · describe"),
        ("/ · r", "filter · refresh"),
        ("Editor", ""),
        ("i · Esc", "edit · stop editing"),
        ("Enter · F5 · Ctrl+R", "run"),
        ("Ctrl+A", "ask Cryo AI to write the query"),
        ("Results", ""),
        ("h j k l · g G", "move · first / last row"),
        ("[ ]", "previous / next result"),
        ("v · y · Y", "view value · copy cell · copy row as JSON"),
        ("Commands", ""),
        (":run :explain", "run or explain the editor"),
        (":describe T  :use DB", "describe a table · switch database"),
        (":conn  :history", "switch connection · reuse a query"),
        (":limit N  :format", "row cap · format the editor"),
        (":clear", "start a new query"),
        (":disconnect  :q", "back to connections · quit"),
    ];
    let lines: Vec<Line> = rows
        .iter()
        .map(|(keys, what)| {
            if what.is_empty() {
                Line::from(Span::styled(
                    *keys,
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                ))
            } else {
                Line::from(vec![
                    Span::raw(format!("  {keys:<24}")),
                    Span::styled(*what, Style::default().fg(MUTED)),
                ])
            }
        })
        .collect();
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines).block(block("Keys · Esc closes", true)),
        area,
    );
}

fn picker(frame: &mut Frame<'_>, app: &mut App) {
    let title = match app.picker_kind {
        PickerKind::Database => "Use database",
        PickerKind::Connection => "Switch connection",
        PickerKind::History => "History",
    };
    let area = centered(80, 20, frame.area());
    let items: Vec<ListItem> = app
        .picker
        .iter()
        .map(|item| ListItem::new(item.split_whitespace().collect::<Vec<_>>().join(" ")))
        .collect();
    frame.render_widget(Clear, area);
    frame.render_stateful_widget(
        List::new(items)
            .block(block(format!("{title} · Enter picks · Esc closes"), true))
            .highlight_style(Style::default().bg(SELECTED).add_modifier(Modifier::BOLD))
            .highlight_symbol("› "),
        area,
        &mut app.picker_state,
    );
}

fn form(frame: &mut Frame<'_>, app: &mut App) {
    let area = centered(64, 22, frame.area());
    frame.render_widget(Clear, area);
    let outer = block(
        "New connection · Tab next field · ←/→ driver · Enter saves",
        true,
    );
    let inner = outer.inner(area);
    frame.render_widget(outer, area);
    let mut constraints = vec![Constraint::Length(1)];
    constraints.extend(FORM_FIELDS.iter().map(|_| Constraint::Length(2)));
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(inner);
    let drivers: Vec<Span> = FORM_DRIVERS
        .iter()
        .enumerate()
        .map(|(ix, name)| {
            if ix == app.form.driver {
                Span::styled(
                    format!(" {name} "),
                    Style::default().bg(ACCENT).fg(Color::Black),
                )
            } else {
                Span::styled(format!(" {name} "), Style::default().fg(MUTED))
            }
        })
        .collect();
    frame.render_widget(Paragraph::new(Line::from(drivers)), rows[0]);
    let file_based = matches!(FORM_DRIVERS[app.form.driver], "sqlite" | "duckdb");
    for (ix, name) in FORM_FIELDS.iter().enumerate() {
        let enabled = match *name {
            "File" => file_based,
            "Name" => true,
            _ => !file_based,
        };
        let focused = ix == app.form.field;
        let parts = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(11), Constraint::Min(5)])
            .split(rows[ix + 1]);
        let label_style = if !enabled {
            Style::default().fg(Color::DarkGray)
        } else if focused {
            Style::default().fg(ACCENT).bold()
        } else {
            Style::default().fg(MUTED)
        };
        frame.render_widget(Paragraph::new(*name).style(label_style), parts[0]);
        let input = &mut app.form.inputs[ix];
        input.set_block(Block::default());
        input.set_cursor_style(if focused {
            Style::default().add_modifier(Modifier::REVERSED)
        } else {
            Style::default()
        });
        frame.render_widget(&*input, parts[1]);
    }
}

fn cell(frame: &mut Frame<'_>, app: &App) {
    let area = centered(
        frame.area().width.saturating_sub(10),
        frame.area().height.saturating_sub(6),
        frame.area(),
    );
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(app.cell_text.clone())
            .wrap(Wrap { trim: false })
            .scroll((app.cell_scroll, 0))
            .block(block("Value · j/k scroll · y copies · Esc closes", true)),
        area,
    );
}

fn ask(frame: &mut Frame<'_>, app: &mut App) {
    let area = centered(76, 7, frame.area());
    frame.render_widget(Clear, area);
    app.prompt.set_block(block(
        "Ask Cryo AI for a query · Enter sends · Esc cancels",
        true,
    ));
    app.prompt
        .set_cursor_style(Style::default().add_modifier(Modifier::REVERSED));
    frame.render_widget(&app.prompt, area);
}
