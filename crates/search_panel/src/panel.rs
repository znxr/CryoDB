use actions::workspace::FocusSearch;
use gpui::Action;
use ui::prelude::*;
use workspace::{DockPosition, Panel};

use crate::SearchPanel;

impl Panel for SearchPanel {
    fn position(&self) -> DockPosition {
        DockPosition::Left
    }

    fn title(&self) -> SharedString {
        SharedString::from(t("Search catalog"))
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

    fn reset(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.clear(cx));
    }

    fn focus_action(&self) -> Option<Box<dyn Action>> {
        Some(Box::new(FocusSearch))
    }
}
