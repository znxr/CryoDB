use actions::{
    assistant::{ToggleAssistant, ToggleAssistantFullscreen},
    editor,
    grid::{
        AddRow, ApplyChanges, CancelCellEdit, ClearSelection, CommitCellEdit, CopySelection,
        DeleteRows, DuplicateRows, EditCell, FirstResultsPage, LastResultsPage, MoveDown, MoveLeft,
        MoveRight, MoveToFirstRow, MoveToLastRow, MoveToRowEnd, MoveToRowStart, MoveUp, NextCell,
        NextResultsPage, OpenReferencedRow, PageDown, PageUp, PreviousCell, PreviousResultsPage,
        RedoChange, SelectAll, SelectDown, SelectLeft, SelectRight, SelectUp, SetNull, UndoChange,
    },
    menu::{Cancel, Confirm, SelectFirst, SelectLast, SelectNext, SelectPrevious},
    query::{
        CancelQuery, ExplainQuery, FormatQuery, RunAll, RunQuery, SaveQuery, SwitchFocus,
        ToggleResults,
    },
    workspace::{
        ActivateNextItem, ActivatePreviousItem, CloseActiveItem, FocusExplorer, FocusHistory,
        FocusSavedQueries, FocusSearch, NewConnection, NewQuery, OpenConsole, OpenSettings, Quit,
        ToggleCommandPalette, ToggleLeftDock, ToggleNotifications,
    },
};
use gpui::{App, KeyBinding};

const WORKSPACE: Option<&str> = Some("Workspace");
const GRID: Option<&str> = Some("Grid");
const CELL_EDITOR: Option<&str> = Some("CellEditor");
const QUERY_EDITOR: Option<&str> = Some("QueryEditor");
const MENU_CONTEXTS: [&str; 2] = ["Modal", "Picker"];
const PANEL_CONTEXTS: [&str; 3] = ["SearchPanel", "HistoryPanel", "SavedQueriesPanel"];

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("secondary-q", Quit, None),
        KeyBinding::new("secondary-b", ToggleLeftDock, WORKSPACE),
        KeyBinding::new("secondary-l", ToggleAssistant, WORKSPACE),
        KeyBinding::new("secondary-shift-l", ToggleAssistantFullscreen, WORKSPACE),
        KeyBinding::new("secondary-n", NewConnection, WORKSPACE),
        KeyBinding::new("secondary-t", NewQuery, WORKSPACE),
        KeyBinding::new("secondary-w", CloseActiveItem, WORKSPACE),
        KeyBinding::new("ctrl-tab", ActivateNextItem, WORKSPACE),
        KeyBinding::new("ctrl-shift-tab", ActivatePreviousItem, WORKSPACE),
        KeyBinding::new("secondary-k", ToggleCommandPalette, WORKSPACE),
        KeyBinding::new("secondary-,", OpenSettings, WORKSPACE),
        KeyBinding::new("ctrl-`", OpenConsole, WORKSPACE),
        KeyBinding::new("secondary-shift-e", FocusExplorer, WORKSPACE),
        KeyBinding::new("secondary-shift-f", FocusSearch, WORKSPACE),
        KeyBinding::new("secondary-shift-h", FocusHistory, WORKSPACE),
        KeyBinding::new("secondary-shift-s", FocusSavedQueries, WORKSPACE),
        KeyBinding::new("secondary-shift-n", ToggleNotifications, WORKSPACE),
        KeyBinding::new("secondary-enter", RunQuery, WORKSPACE),
        KeyBinding::new("secondary-alt-enter", RunAll, WORKSPACE),
        KeyBinding::new("secondary-shift-enter", ExplainQuery, WORKSPACE),
        KeyBinding::new("secondary-.", CancelQuery, WORKSPACE),
        KeyBinding::new("secondary-shift-i", FormatQuery, WORKSPACE),
        KeyBinding::new("secondary-s", SaveQuery, WORKSPACE),
        KeyBinding::new("secondary-j", ToggleResults, WORKSPACE),
        KeyBinding::new("secondary-shift-g", actions::query::ChartResults, WORKSPACE),
        KeyBinding::new("f6", SwitchFocus, Some("QueryItem")),
        KeyBinding::new("secondary-a", SelectAll, GRID),
        KeyBinding::new("secondary-c", CopySelection, GRID),
        KeyBinding::new("escape", ClearSelection, GRID),
        KeyBinding::new("enter", EditCell, GRID),
        KeyBinding::new("f2", EditCell, GRID),
        KeyBinding::new("tab", NextCell, GRID),
        KeyBinding::new("shift-tab", PreviousCell, GRID),
        KeyBinding::new("delete", DeleteRows, GRID),
        KeyBinding::new("shift-delete", SetNull, GRID),
        KeyBinding::new("insert", AddRow, GRID),
        KeyBinding::new("secondary-d", DuplicateRows, GRID),
        KeyBinding::new("alt-enter", OpenReferencedRow, GRID),
        KeyBinding::new("shift-enter", actions::grid::ViewCell, GRID),
        KeyBinding::new("secondary-z", UndoChange, GRID),
        KeyBinding::new("secondary-shift-z", RedoChange, GRID),
        KeyBinding::new("secondary-y", RedoChange, GRID),
        KeyBinding::new("secondary-s", ApplyChanges, GRID),
        KeyBinding::new("up", MoveUp, GRID),
        KeyBinding::new("down", MoveDown, GRID),
        KeyBinding::new("left", MoveLeft, GRID),
        KeyBinding::new("right", MoveRight, GRID),
        KeyBinding::new("shift-up", SelectUp, GRID),
        KeyBinding::new("shift-down", SelectDown, GRID),
        KeyBinding::new("shift-left", SelectLeft, GRID),
        KeyBinding::new("shift-right", SelectRight, GRID),
        KeyBinding::new("home", MoveToRowStart, GRID),
        KeyBinding::new("end", MoveToRowEnd, GRID),
        KeyBinding::new("secondary-home", MoveToFirstRow, GRID),
        KeyBinding::new("secondary-end", MoveToLastRow, GRID),
        KeyBinding::new("pageup", PageUp, GRID),
        KeyBinding::new("pagedown", PageDown, GRID),
        KeyBinding::new("secondary-pagedown", NextResultsPage, GRID),
        KeyBinding::new("secondary-pageup", PreviousResultsPage, GRID),
        KeyBinding::new("secondary-right", NextResultsPage, GRID),
        KeyBinding::new("secondary-left", PreviousResultsPage, GRID),
        KeyBinding::new("secondary-alt-home", FirstResultsPage, GRID),
        KeyBinding::new("secondary-alt-end", LastResultsPage, GRID),
        KeyBinding::new("escape", CancelCellEdit, CELL_EDITOR),
        KeyBinding::new("enter", CommitCellEdit, CELL_EDITOR),
        KeyBinding::new("tab", NextCell, CELL_EDITOR),
        KeyBinding::new("shift-tab", PreviousCell, CELL_EDITOR),
        KeyBinding::new("secondary-a", editor::SelectAll, QUERY_EDITOR),
        KeyBinding::new("secondary-c", editor::Copy, QUERY_EDITOR),
        KeyBinding::new("secondary-x", editor::Cut, QUERY_EDITOR),
        KeyBinding::new("secondary-v", editor::Paste, QUERY_EDITOR),
        KeyBinding::new("secondary-z", editor::Undo, QUERY_EDITOR),
        KeyBinding::new("secondary-shift-z", editor::Redo, QUERY_EDITOR),
        KeyBinding::new("secondary-y", editor::Redo, QUERY_EDITOR),
        KeyBinding::new("secondary-f", editor::Find, QUERY_EDITOR),
        KeyBinding::new("secondary-h", editor::Replace, QUERY_EDITOR),
        KeyBinding::new("f3", editor::FindNext, QUERY_EDITOR),
        KeyBinding::new("shift-f3", editor::FindPrevious, QUERY_EDITOR),
        KeyBinding::new("secondary-d", editor::SelectNextOccurrence, QUERY_EDITOR),
        KeyBinding::new(
            "secondary-shift-d",
            editor::SelectAllOccurrences,
            QUERY_EDITOR,
        ),
        KeyBinding::new("secondary-alt-up", editor::AddCursorAbove, QUERY_EDITOR),
        KeyBinding::new("secondary-alt-down", editor::AddCursorBelow, QUERY_EDITOR),
    ]);

    for context in MENU_CONTEXTS {
        let context = Some(context);
        cx.bind_keys([
            KeyBinding::new("escape", Cancel, context),
            KeyBinding::new("enter", Confirm, context),
            KeyBinding::new("up", SelectPrevious, context),
            KeyBinding::new("down", SelectNext, context),
            KeyBinding::new("home", SelectFirst, context),
            KeyBinding::new("end", SelectLast, context),
        ]);
    }

    cx.bind_keys(PANEL_CONTEXTS.map(|context| KeyBinding::new("escape", Cancel, Some(context))));
}
