use ui::prelude::*;
use workspace::{DockPosition, Panel};

use crate::SavedQueriesPanel;

impl Panel for SavedQueriesPanel {
    fn position(&self) -> DockPosition {
        DockPosition::Left
    }

    fn title(&self) -> SharedString {
        SharedString::from("Saved queries")
    }

    fn icon(&self) -> IconName {
        IconName::Bookmark
    }

    fn order(&self) -> u32 {
        3
    }

    fn default_width(&self) -> Pixels {
        px(340.)
    }

    fn key_hint(&self) -> Option<SharedString> {
        Some(SharedString::from("Ctrl Shift S"))
    }
}
