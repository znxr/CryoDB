use actions::{
    assistant::{ToggleAssistant, ToggleAssistantFullscreen},
    grid::{ClearSelection, CopySelection, SelectAll},
    menu::{Cancel, Confirm, SelectFirst, SelectLast, SelectNext, SelectPrevious},
    query::{ExplainQuery, FormatQuery, RunQuery, SaveQuery, ToggleResults},
    workspace::{
        ActivateNextItem, ActivatePreviousItem, CloseActiveItem, FocusExplorer, FocusHistory,
        FocusSavedQueries, FocusSearch, NewConnection, NewQuery, OpenConsole, OpenSettings, Quit,
        ToggleCommandPalette, ToggleLeftDock, ToggleNotifications, ToggleRightDock,
    },
};
use gpui::{App, KeyBinding};

const WORKSPACE: Option<&str> = Some("Workspace");
const GRID: Option<&str> = Some("Grid");
const MENU_CONTEXTS: [&str; 3] = ["Modal", "Picker", "ConnectionDialog"];

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("secondary-q", Quit, None),
        KeyBinding::new("secondary-b", ToggleLeftDock, WORKSPACE),
        KeyBinding::new("secondary-alt-b", ToggleRightDock, WORKSPACE),
        KeyBinding::new("secondary-l", ToggleAssistant, WORKSPACE),
        KeyBinding::new("secondary-shift-l", ToggleAssistantFullscreen, WORKSPACE),
        KeyBinding::new("secondary-n", NewConnection, WORKSPACE),
        KeyBinding::new("secondary-t", NewQuery, WORKSPACE),
        KeyBinding::new("secondary-w", CloseActiveItem, WORKSPACE),
        KeyBinding::new("ctrl-tab", ActivateNextItem, WORKSPACE),
        KeyBinding::new("ctrl-shift-tab", ActivatePreviousItem, WORKSPACE),
        KeyBinding::new("secondary-k", ToggleCommandPalette, WORKSPACE),
        KeyBinding::new("secondary-shift-p", ToggleCommandPalette, WORKSPACE),
        KeyBinding::new("secondary-,", OpenSettings, WORKSPACE),
        KeyBinding::new("ctrl-`", OpenConsole, WORKSPACE),
        KeyBinding::new("secondary-shift-e", FocusExplorer, WORKSPACE),
        KeyBinding::new("secondary-shift-f", FocusSearch, WORKSPACE),
        KeyBinding::new("secondary-shift-h", FocusHistory, WORKSPACE),
        KeyBinding::new("secondary-shift-s", FocusSavedQueries, WORKSPACE),
        KeyBinding::new("secondary-shift-n", ToggleNotifications, WORKSPACE),
        KeyBinding::new("secondary-enter", RunQuery, WORKSPACE),
        KeyBinding::new("secondary-shift-enter", ExplainQuery, WORKSPACE),
        KeyBinding::new("secondary-shift-i", FormatQuery, WORKSPACE),
        KeyBinding::new("secondary-s", SaveQuery, WORKSPACE),
        KeyBinding::new("secondary-j", ToggleResults, WORKSPACE),
        KeyBinding::new("secondary-a", SelectAll, GRID),
        KeyBinding::new("secondary-c", CopySelection, GRID),
        KeyBinding::new("escape", ClearSelection, GRID),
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
}
