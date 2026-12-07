use actions::workspace::FocusExplorer;
use gpui::Action;
use ui::prelude::*;
use workspace::{DockPosition, Panel};

use crate::Explorer;

impl Panel for Explorer {
    fn position(&self) -> DockPosition {
        DockPosition::Left
    }

    fn title(&self) -> SharedString {
        SharedString::from(t("Explorer"))
    }

    fn icon(&self) -> IconName {
        IconName::Database
    }

    fn order(&self) -> u32 {
        0
    }

    fn default_width(&self) -> Pixels {
        px(296.)
    }

    fn reset(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.filter.update(cx, |input, cx| input.clear(cx));
    }

    fn focus_action(&self) -> Option<Box<dyn Action>> {
        Some(Box::new(FocusExplorer))
    }
}
