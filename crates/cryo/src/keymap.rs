use actions::{
    assistant::{ToggleAssistant, ToggleAssistantFullscreen},
    editor,
    grid::{ClearSelection, CopySelection, SelectAll},
    menu::{Cancel, Confirm, SelectFirst, SelectLast, SelectNext, SelectPrevious},
    query::{CancelQuery, ExplainQuery, FormatQuery, RunAll, RunQuery, SaveQuery, ToggleResults},
    workspace::{
        ActivateNextItem, ActivatePreviousItem, CloseActiveItem, FocusExplorer, FocusHistory,
        FocusSavedQueries, FocusSearch, NewConnection, NewQuery, OpenConsole, OpenSettings, Quit,
        ToggleCommandPalette, ToggleLeftDock, ToggleNotifications,
    },
};
use gpui::{App, KeyBinding};

const WORKSPACE: Option<&str> = Some("Workspace");
const GRID: Option<&str> = Some("Grid");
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
        KeyBinding::new("secondary-a", SelectAll, GRID),
        KeyBinding::new("secondary-c", CopySelection, GRID),
        KeyBinding::new("escape", ClearSelection, GRID),
        KeyBinding::new("secondary-a", editor::SelectAll, QUERY_EDITOR),
        KeyBinding::new("secondary-c", editor::Copy, QUERY_EDITOR),
        KeyBinding::new("secondary-x", editor::Cut, QUERY_EDITOR),
        KeyBinding::new("secondary-v", editor::Paste, QUERY_EDITOR),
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
