use actions::workspace::FocusSavedQueries;
use gpui::Action;
use ui::prelude::*;
use workspace::{DockPosition, Panel};

use crate::SavedQueriesPanel;

impl Panel for SavedQueriesPanel {
    fn position(&self) -> DockPosition {
        DockPosition::Left
    }

    fn title(&self) -> SharedString {
        SharedString::from(t("Saved queries"))
    }

    fn icon(&self) -> IconName {
        IconName::Bookmark
    }

    fn order(&self) -> u32 {
        3
    }

    fn default_width(&self) -> Pixels {
        px(320.)
    }

    fn reset(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.clear(cx));
    }

    fn focus_action(&self) -> Option<Box<dyn Action>> {
        Some(Box::new(FocusSavedQueries))
    }
}
