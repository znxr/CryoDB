use actions::workspace::FocusHistory;
use gpui::Action;
use ui::prelude::*;
use workspace::{DockPosition, Panel};

use crate::HistoryPanel;

impl Panel for HistoryPanel {
    fn position(&self) -> DockPosition {
        DockPosition::Left
    }

    fn title(&self) -> SharedString {
        SharedString::from(t("History"))
    }

    fn icon(&self) -> IconName {
        IconName::History
    }

    fn order(&self) -> u32 {
        2
    }

    fn default_width(&self) -> Pixels {
        px(320.)
    }

    fn focus_action(&self) -> Option<Box<dyn Action>> {
        Some(Box::new(FocusHistory))
    }
}
