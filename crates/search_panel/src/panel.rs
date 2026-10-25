use ui::prelude::*;
use workspace::{DockPosition, Panel};

use crate::SearchPanel;

impl Panel for SearchPanel {
    fn position(&self) -> DockPosition {
        DockPosition::Left
    }

    fn title(&self) -> SharedString {
        SharedString::from("Search catalog")
    }

    fn icon(&self) -> IconName {
        IconName::Search
    }

    fn order(&self) -> u32 {
        1
    }

    fn default_width(&self) -> Pixels {
        px(320.)
    }

    fn key_hint(&self) -> Option<SharedString> {
        Some(SharedString::from("Ctrl Shift F"))
    }
}
