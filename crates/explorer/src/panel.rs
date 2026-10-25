use ui::prelude::*;
use workspace::{DockPosition, Panel};

use crate::Explorer;

impl Panel for Explorer {
    fn position(&self) -> DockPosition {
        DockPosition::Left
    }

    fn title(&self) -> SharedString {
        SharedString::from("Explorer")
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

    fn key_hint(&self) -> Option<SharedString> {
        Some(SharedString::from("Ctrl Shift E"))
    }
}
