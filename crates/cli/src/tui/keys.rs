use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tui_textarea::{CursorMove, Input};

use domain::ResultSet as _;

use crate::{
    args::TargetArgs,
    tui::{
        app::editor,
        state::{App, FORM_DRIVERS, FORM_FIELDS, Mode, Output, Pane, PickerKind, Screen},
    },
};

fn ctrl(key: &KeyEvent, ch: char) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char(ch)
}

pub fn handle(app: &mut App, key: KeyEvent) {
    if ctrl(&key, 'c') {
        if !app.cancel() && app.mode == Mode::Normal {
            app.quit = true;
        }
        if !matches!(app.mode, Mode::Normal | Mode::Insert) {
            app.mode = Mode::Normal;
        }
        return;
    }
    match app.mode {
        Mode::Help => {
            if matches!(
                key.code,
                KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('?')
            ) {
                app.mode = Mode::Normal;
            }
        }
        Mode::Insert => insert(app, key),
        Mode::Command | Mode::Filter | Mode::Ask => line(app, key),
        Mode::Picker => picker(app, key),
        Mode::Form => form(app, key),
        Mode::Cell => cell(app, key),
        Mode::Normal => match app.screen {
            Screen::Connections => connections(app, key),
            Screen::Workspace => workspace(app, key),
        },
    }
}

pub fn paste(app: &mut App, text: String) {
    match app.mode {
        Mode::Command | Mode::Filter | Mode::Ask => {
            app.prompt.insert_str(text.replace(['\r', '\n'], " "));
        }
        Mode::Form => {
            let field = app.form.field;
            app.form.inputs[field].insert_str(text.lines().next().unwrap_or_default());
        }
        Mode::Insert => {
            app.editor.insert_str(text.replace("\r\n", "\n"));
        }
        Mode::Normal if app.screen == Screen::Workspace => {
            app.editor.insert_str(text.replace("\r\n", "\n"));
            app.pane = Pane::Editor;
        }
        _ => {}
    }
}

fn open_line(app: &mut App, mode: Mode, text: &str) {
    app.prompt = editor();
    app.prompt
        .set_line_number_style(ratatui::style::Style::default());
    app.prompt.remove_line_number();
    app.prompt.insert_str(text);
    app.mode = mode;
}

fn connections(app: &mut App, key: KeyEvent) {
    let count = app.visible_connections().len();
    match key.code {
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Char('?') => app.mode = Mode::Help,
        KeyCode::Char('j') | KeyCode::Down => step(&mut app.connection_state, count, 1),
        KeyCode::Char('k') | KeyCode::Up => step(&mut app.connection_state, count, -1),
        KeyCode::Char('g') | KeyCode::Home => app.connection_state.select((count > 0).then_some(0)),
        KeyCode::Char('G') | KeyCode::End => app.connection_state.select(count.checked_sub(1)),
        KeyCode::Enter | KeyCode::Char('l') => app.connect_selected(),
        KeyCode::Char('n') => app.mode = Mode::Form,
        KeyCode::Char('/') => {
            let filter = app.connection_filter.clone();
            open_line(app, Mode::Filter, &filter);
        }
        KeyCode::Char(':') => open_line(app, Mode::Command, ""),
        KeyCode::Esc => {
            app.connection_filter.clear();
            app.connection_state
                .select((!app.visible_connections().is_empty()).then_some(0));
        }
        _ => {}
    }
}

fn step(state: &mut ratatui::widgets::ListState, count: usize, delta: isize) {
    if count == 0 {
        state.select(None);
        return;
    }
    let current = state.selected().unwrap_or(0) as isize;
    let next = (current + delta).clamp(0, count as isize - 1);
    state.select(Some(next as usize));
}

fn workspace(app: &mut App, key: KeyEvent) {
    if app.pending_window {
        app.pending_window = false;
        app.pane = match key.code {
            KeyCode::Char('h') | KeyCode::Left => Pane::Explorer,
            KeyCode::Char('k') | KeyCode::Up => Pane::Editor,
            KeyCode::Char('j') | KeyCode::Down => Pane::Results,
            KeyCode::Char('l') | KeyCode::Right => {
                if app.pane == Pane::Explorer {
                    Pane::Editor
                } else {
                    app.pane
                }
            }
            KeyCode::Char('w') => app.pane.next(),
            _ => app.pane,
        };
        return;
    }
    if ctrl(&key, 'w') {
        app.pending_window = true;
        return;
    }
    if ctrl(&key, 'a') {
        open_line(app, Mode::Ask, "");
        return;
    }
    if ctrl(&key, 'r') || key.code == KeyCode::F(5) {
        app.run_editor();
        return;
    }
    match key.code {
        KeyCode::Tab => {
            app.pane = app.pane.next();
            return;
        }
        KeyCode::BackTab => {
            app.pane = app.pane.previous();
            return;
        }
        KeyCode::Char(':') => {
            open_line(app, Mode::Command, "");
            return;
        }
        KeyCode::Char('?') => {
            app.mode = Mode::Help;
            return;
        }
        KeyCode::Char('q') => {
            app.quit = true;
            return;
        }
        _ => {}
    }
    match app.pane {
        Pane::Explorer => explorer(app, key),
        Pane::Editor => match key.code {
            KeyCode::Char('i') | KeyCode::Char('a') => app.mode = Mode::Insert,
            KeyCode::Char('o') => {
                app.editor.move_cursor(CursorMove::End);
                app.editor.insert_newline();
                app.mode = Mode::Insert;
            }
            KeyCode::Enter => app.run_editor(),
            _ => {}
        },
        Pane::Results => results(app, key),
    }
}

fn explorer(app: &mut App, key: KeyEvent) {
    let count = app.tree.len();
    match key.code {
        KeyCode::Char('j') | KeyCode::Down => step(&mut app.tree_state, count, 1),
        KeyCode::Char('k') | KeyCode::Up => step(&mut app.tree_state, count, -1),
        KeyCode::Char('g') | KeyCode::Home => app.tree_state.select((count > 0).then_some(0)),
        KeyCode::Char('G') | KeyCode::End => app.tree_state.select(count.checked_sub(1)),
        KeyCode::PageDown => step(&mut app.tree_state, count, 10),
        KeyCode::PageUp => step(&mut app.tree_state, count, -10),
        KeyCode::Char('l') | KeyCode::Right => app.toggle_selected(Some(true)),
        KeyCode::Char('h') | KeyCode::Left => app.toggle_selected(Some(false)),
        KeyCode::Char(' ') => app.toggle_selected(None),
        KeyCode::Enter => app.preview_selected(),
        KeyCode::Char('d') => app.describe_selected(),
        KeyCode::Char('r') => app.refresh_catalog(),
        KeyCode::Char('s') => {
            if let Some(name) = app.qualified_selected() {
                app.editor = editor();
                app.editor
                    .insert_str(format!("SELECT *\nFROM {name}\nLIMIT 100;"));
                app.pane = Pane::Editor;
            }
        }
        KeyCode::Char('/') => {
            let filter = app.tree_filter.clone();
            open_line(app, Mode::Filter, &filter);
        }
        KeyCode::Esc => {
            app.tree_filter.clear();
            app.rebuild_tree();
        }
        _ => {}
    }
}

fn results(app: &mut App, key: KeyEvent) {
    let rows = match app.results.get(app.result_ix).map(|tab| &tab.output) {
        Some(Output::Rows(rows)) => Some((
            domain::ResultSet::row_count(rows.as_ref()),
            rows.columns().len(),
        )),
        _ => None,
    };
    match key.code {
        KeyCode::Char('[') => {
            app.result_ix = app.result_ix.saturating_sub(1);
            app.grid.select(Some(0));
            app.column = 0;
            app.column_offset = 0;
            return;
        }
        KeyCode::Char(']') => {
            if app.result_ix + 1 < app.results.len() {
                app.result_ix += 1;
                app.grid.select(Some(0));
                app.column = 0;
                app.column_offset = 0;
            }
            return;
        }
        _ => {}
    }
    let Some((count, width)) = rows else {
        return;
    };
    let row = app.grid.selected().unwrap_or(0);
    let move_to =
        |app: &mut App, next: usize| app.grid.select(Some(next.min(count.saturating_sub(1))));
    match key.code {
        KeyCode::Char('j') | KeyCode::Down => move_to(app, row + 1),
        KeyCode::Char('k') | KeyCode::Up => move_to(app, row.saturating_sub(1)),
        KeyCode::PageDown => move_to(app, row + 20),
        KeyCode::PageUp => move_to(app, row.saturating_sub(20)),
        KeyCode::Char('g') | KeyCode::Home => move_to(app, 0),
        KeyCode::Char('G') | KeyCode::End => move_to(app, count.saturating_sub(1)),
        KeyCode::Char('l') | KeyCode::Right => {
            app.column = (app.column + 1).min(width.saturating_sub(1))
        }
        KeyCode::Char('h') | KeyCode::Left => app.column = app.column.saturating_sub(1),
        KeyCode::Char('0') => app.column = 0,
        KeyCode::Char('$') => app.column = width.saturating_sub(1),
        KeyCode::Char('v') | KeyCode::Enter => {
            if let Some(text) = app.current_cell() {
                app.cell_text = pretty(&text);
                app.cell_scroll = 0;
                app.mode = Mode::Cell;
            }
        }
        KeyCode::Char('y') => {
            if let Some(text) = app.current_cell() {
                copy(app, &text);
            }
        }
        KeyCode::Char('Y') => {
            if let Some(text) = app.current_row_json() {
                copy(app, &text);
            }
        }
        _ => {}
    }
}

fn pretty(text: &str) -> String {
    let trimmed = text.trim_start();
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && let Ok(value) = serde_json::from_str::<serde_json::Value>(text)
        && let Ok(pretty) = serde_json::to_string_pretty(&value)
    {
        return pretty;
    }
    text.to_string()
}

pub fn copy(app: &mut App, text: &str) {
    use std::io::Write;
    let encoded = base64(text.as_bytes());
    let mut out = std::io::stdout();
    let _ = write!(out, "\x1b]52;c;{encoded}\x07");
    let _ = out.flush();
    app.status = format!("Copied {} characters.", text.chars().count());
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn insert(app: &mut App, key: KeyEvent) {
    if key.code == KeyCode::Esc {
        app.mode = Mode::Normal;
        return;
    }
    if key.code == KeyCode::F(5)
        || ctrl(&key, 'r')
        || (key.code == KeyCode::Enter
            && key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT))
    {
        app.mode = Mode::Normal;
        app.run_editor();
        return;
    }
    app.editor.input(Input::from(key));
}

fn line(app: &mut App, key: KeyEvent) {
    match key.code {
        KeyCode::Esc => {
            app.mode = Mode::Normal;
            if app.screen == Screen::Workspace {
                app.tree_filter.clear();
                app.rebuild_tree();
            }
        }
        KeyCode::Enter => {
            let text = app.prompt.lines().join(" ");
            let mode = app.mode;
            app.mode = Mode::Normal;
            match mode {
                Mode::Command => command(app, text.trim()),
                Mode::Ask if !text.trim().is_empty() => app.ask(text.trim().to_string()),
                Mode::Filter => {}
                _ => {}
            }
        }
        _ => {
            if key.code != KeyCode::Enter {
                app.prompt.input(Input::from(key));
            }
            if app.mode == Mode::Filter {
                let text = app.prompt.lines().join("");
                if app.screen == Screen::Connections {
                    app.connection_filter = text;
                    let count = app.visible_connections().len();
                    app.connection_state.select((count > 0).then_some(0));
                } else {
                    app.tree_filter = text;
                    app.rebuild_tree();
                    app.tree_state.select((!app.tree.is_empty()).then_some(0));
                }
            }
        }
    }
}

fn command(app: &mut App, text: &str) {
    let (name, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    let rest = rest.trim();
    match name {
        "" => {}
        "q" | "quit" | "exit" => app.quit = true,
        "help" | "h" => app.mode = Mode::Help,
        "run" | "r" => app.run_editor(),
        "explain" => {
            let sql = app.editor.lines().join("\n");
            app.execute(format!("EXPLAIN {sql}"), String::from("Plan"));
        }
        "describe" | "desc" | "d" if !rest.is_empty() => app.describe(rest.to_string()),
        "use" | "db" => {
            if rest.is_empty() {
                app.list_databases();
            } else {
                app.use_database(rest);
            }
        }
        "conn" | "connect" | "c" => {
            if rest.is_empty() {
                let names = app
                    .connections
                    .iter()
                    .map(|connection| connection.name.clone())
                    .collect();
                app.open_picker(PickerKind::Connection, names);
            } else {
                app.connect(TargetArgs {
                    connection: Some(rest.to_string()),
                    ..TargetArgs::default()
                });
            }
        }
        "history" => {
            let items = app.history.clone();
            app.open_picker(PickerKind::History, items);
        }
        "limit" => match rest.parse::<usize>() {
            Ok(0) => {
                app.max_rows = None;
                app.status = String::from("No row cap.");
            }
            Ok(limit) => {
                app.max_rows = Some(limit);
                app.status = format!("Results stop at {limit} rows.");
            }
            Err(_) => app.status = String::from(":limit takes a number; 0 removes the cap."),
        },
        "format" | "fmt" => {
            let sql = app.editor.lines().join("\n");
            let formatted = engine::sql_format::format_sql(&sql, true);
            app.editor = editor();
            app.editor.insert_str(formatted);
        }
        "ai" | "ask" => {
            if rest.is_empty() {
                open_line(app, Mode::Ask, "");
            } else {
                app.ask(rest.to_string());
            }
        }
        "refresh" => app.refresh_catalog(),
        "clear" | "new" if app.screen == Screen::Workspace => {
            app.editor = editor();
            app.pane = Pane::Editor;
            app.mode = Mode::Insert;
        }
        "disconnect" | "close" => app.disconnect(),
        "new" if app.screen == Screen::Connections => app.mode = Mode::Form,
        other => app.status = format!("Unknown command :{other} — :help lists them."),
    }
}

fn picker(app: &mut App, key: KeyEvent) {
    let count = app.picker.len();
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => app.mode = Mode::Normal,
        KeyCode::Char('j') | KeyCode::Down => step(&mut app.picker_state, count, 1),
        KeyCode::Char('k') | KeyCode::Up => step(&mut app.picker_state, count, -1),
        KeyCode::Enter => app.pick(),
        _ => {}
    }
}

fn form(app: &mut App, key: KeyEvent) {
    let file_based = matches!(FORM_DRIVERS[app.form.driver], "sqlite" | "duckdb");
    let enabled = |ix: usize| match FORM_FIELDS[ix] {
        "File" => file_based,
        "Name" => true,
        _ => !file_based,
    };
    let advance = |app: &mut App, forward: bool| {
        let count = FORM_FIELDS.len();
        let mut field = app.form.field;
        for _ in 0..count {
            field = if forward {
                (field + 1) % count
            } else {
                (field + count - 1) % count
            };
            if enabled(field) {
                break;
            }
        }
        app.form.field = field;
    };
    match key.code {
        KeyCode::Esc => app.mode = Mode::Normal,
        KeyCode::Tab | KeyCode::Down => advance(app, true),
        KeyCode::BackTab | KeyCode::Up => advance(app, false),
        KeyCode::Left
            if key.modifiers.contains(KeyModifiers::CONTROL)
                || app.form.inputs[app.form.field].is_empty() =>
        {
            app.form.driver = (app.form.driver + FORM_DRIVERS.len() - 1) % FORM_DRIVERS.len();
            if !enabled(app.form.field) {
                app.form.field = 0;
            }
        }
        KeyCode::Right
            if key.modifiers.contains(KeyModifiers::CONTROL)
                || app.form.inputs[app.form.field].is_empty() =>
        {
            app.form.driver = (app.form.driver + 1) % FORM_DRIVERS.len();
            if !enabled(app.form.field) {
                app.form.field = 0;
            }
        }
        KeyCode::Enter => app.save_form(),
        _ => {
            let field = app.form.field;
            app.form.inputs[field].input(Input::from(key));
        }
    }
}

fn cell(app: &mut App, key: KeyEvent) {
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('v') => app.mode = Mode::Normal,
        KeyCode::Char('j') | KeyCode::Down => app.cell_scroll = app.cell_scroll.saturating_add(1),
        KeyCode::Char('k') | KeyCode::Up => app.cell_scroll = app.cell_scroll.saturating_sub(1),
        KeyCode::PageDown => app.cell_scroll = app.cell_scroll.saturating_add(20),
        KeyCode::PageUp => app.cell_scroll = app.cell_scroll.saturating_sub(20),
        KeyCode::Char('y') => {
            let text = app.cell_text.clone();
            copy(app, &text);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard_alphabet() {
        assert_eq!(base64(b"Cryo"), "Q3J5bw==");
        assert_eq!(base64(b"ab"), "YWI=");
        assert_eq!(base64(b"abc"), "YWJj");
    }
}
