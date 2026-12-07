use std::{cell::Cell, rc::Rc};

use gpui::{EntityId, IntoElement, Pixels, Styled, canvas, px};

#[derive(Clone, Default)]
pub struct WidthProbe(Rc<Cell<Pixels>>);

impl WidthProbe {
    pub fn width(&self) -> Pixels {
        self.0.get()
    }

    pub fn below(&self, limit: f32) -> bool {
        let width = self.0.get();
        width > px(0.) && width < px(limit)
    }

    pub fn probe(&self, entity: EntityId) -> impl IntoElement + use<> {
        let cell = self.0.clone();
        canvas(
            move |bounds, _, cx| {
                if (cell.get() - bounds.size.width).abs() > px(0.5) {
                    cell.set(bounds.size.width);
                    cx.notify(entity);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}
