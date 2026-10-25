use ui::prelude::*;
use workspace::{DockPosition, Panel};

use crate::HistoryPanel;

impl Panel for HistoryPanel {
    fn position(&self) -> DockPosition {
        DockPosition::Left
    }

    fn title(&self) -> SharedString {
        SharedString::from("History")
    }

    fn icon(&self) -> IconName {
        IconName::History
    }

    fn order(&self) -> u32 {
        2
    }

    fn default_width(&self) -> Pixels {
        px(340.)
    }

    fn key_hint(&self) -> Option<SharedString> {
        Some(SharedString::from("Ctrl Shift H"))
    }
}
