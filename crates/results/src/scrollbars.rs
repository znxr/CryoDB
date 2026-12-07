use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, ScrollHandle, ScrollStrategy, point};
use ui::prelude::*;

use crate::{ResultsView, selection::CellPos};

const BAR: Pixels = px(10.);
const MIN_THUMB: Pixels = px(28.);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Axis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ScrollbarDrag {
    axis: Axis,
    pointer: Pixels,
    scrolled: Pixels,
}

#[derive(Clone, Copy)]
struct Metrics {
    viewport: Pixels,
    content: Pixels,
    scrolled: Pixels,
    track: Pixels,
    thumb: Pixels,
}

impl Metrics {
    fn max_scroll(&self) -> Pixels {
        (self.content - self.viewport).max(px(0.))
    }

    fn thumb_start(&self) -> Pixels {
        let room = self.track - self.thumb;
        let max = self.max_scroll();
        if max <= px(0.) || room <= px(0.) {
            px(0.)
        } else {
            room * (self.scrolled / max).clamp(0., 1.)
        }
    }

    fn per_pixel(&self) -> f32 {
        let room = self.track - self.thumb;
        if room <= px(0.) {
            0.
        } else {
            self.max_scroll() / room
        }
    }
}

impl ResultsView {
    fn list_handle(&self) -> ScrollHandle {
        self.scroll.0.borrow().base_handle.clone()
    }

    fn metrics(&self, axis: Axis, cx: &App) -> Option<Metrics> {
        let layout = self.layout.as_ref()?;
        let scale = cx.theme().fonts.mono_scale();
        let (viewport, content, scrolled) = match axis {
            Axis::Horizontal => (
                self.hscroll.bounds().size.width,
                layout.total_width(scale),
                -self.hscroll.offset().x,
            ),
            Axis::Vertical => {
                let list = self.list_handle();
                (
                    list.bounds().size.height,
                    ui::grid_row_height(cx) * self.page_range().len() as f32,
                    -list.offset().y,
                )
            }
        };
        if viewport <= px(0.) || content <= viewport + px(1.) {
            return None;
        }
        let track = viewport;
        let thumb = (track * (viewport / content)).max(MIN_THUMB).min(track);
        Some(Metrics {
            viewport,
            content,
            scrolled,
            track,
            thumb,
        })
    }

    fn scroll_axis_to(&mut self, axis: Axis, scrolled: Pixels, cx: &mut Context<Self>) {
        let Some(metrics) = self.metrics(axis, cx) else {
            return;
        };
        let scrolled = scrolled.clamp(px(0.), metrics.max_scroll());
        match axis {
            Axis::Horizontal => {
                let offset = self.hscroll.offset();
                self.hscroll.set_offset(point(-scrolled, offset.y));
            }
            Axis::Vertical => {
                let list = self.list_handle();
                let offset = list.offset();
                list.set_offset(point(offset.x, -scrolled));
            }
        }
        cx.notify();
    }

    pub(crate) fn drag_scrollbar(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.scrollbar_drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.scrollbar_drag = None;
            return;
        }
        let Some(metrics) = self.metrics(drag.axis, cx) else {
            return;
        };
        let pointer = match drag.axis {
            Axis::Horizontal => event.position.x,
            Axis::Vertical => event.position.y,
        };
        let scrolled = drag.scrolled + (pointer - drag.pointer) * metrics.per_pixel();
        self.scroll_axis_to(drag.axis, scrolled, cx);
    }

    fn track_click(&mut self, axis: Axis, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some(metrics) = self.metrics(axis, cx) else {
            return;
        };
        let origin = match axis {
            Axis::Horizontal => self.hscroll.bounds().left(),
            Axis::Vertical => self.list_handle().bounds().top(),
        };
        let pointer = match axis {
            Axis::Horizontal => event.position.x,
            Axis::Vertical => event.position.y,
        } - origin;
        let page = metrics.viewport * 0.9;
        let scrolled = if pointer < metrics.thumb_start() {
            metrics.scrolled - page
        } else {
            metrics.scrolled + page
        };
        self.scroll_axis_to(axis, scrolled, cx);
    }

    pub(crate) fn render_scrollbars(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let colors = cx.theme().colors;
        let viewport = self.hscroll.bounds();
        let list = self.list_handle().bounds();
        let header = list.top() - viewport.top();
        [Axis::Horizontal, Axis::Vertical]
            .into_iter()
            .filter_map(|axis| {
                let metrics = self.metrics(axis, cx)?;
                let dragging = self.scrollbar_drag.is_some_and(|drag| drag.axis == axis);
                let thumb_color = if dragging {
                    colors.text_muted.opacity(0.6)
                } else {
                    colors.text_muted.opacity(0.32)
                };
                let hover_color = colors.text_muted.opacity(0.5);
                let thumb = div()
                    .id(("grid-scroll-thumb", axis as usize))
                    .absolute()
                    .rounded_full()
                    .bg(thumb_color)
                    .hover(move |style| style.bg(hover_color))
                    .map(|this| match axis {
                        Axis::Horizontal => this
                            .left(metrics.thumb_start())
                            .w(metrics.thumb)
                            .top(px(2.))
                            .bottom(px(2.)),
                        Axis::Vertical => this
                            .top(metrics.thumb_start())
                            .h(metrics.thumb)
                            .left(px(2.))
                            .right(px(2.)),
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            let pointer = match axis {
                                Axis::Horizontal => event.position.x,
                                Axis::Vertical => event.position.y,
                            };
                            this.scrollbar_drag = Some(ScrollbarDrag {
                                axis,
                                pointer,
                                scrolled: metrics.scrolled,
                            });
                            cx.notify();
                        }),
                    );
                Some(
                    div()
                        .id(("grid-scroll-track", axis as usize))
                        .absolute()
                        .occlude()
                        .map(|this| match axis {
                            Axis::Horizontal => this.left_0().bottom_0().w(metrics.track).h(BAR),
                            Axis::Vertical => this.right_0().top(header).h(metrics.track).w(BAR),
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.track_click(axis, event, cx);
                            }),
                        )
                        .child(thumb)
                        .into_any_element(),
                )
            })
            .collect()
    }

    pub(crate) fn reveal_cell(&self, target: CellPos, cx: &App) {
        let list = self.list_handle();
        let bounds = list.bounds();
        if bounds.size.height <= px(0.) {
            self.scroll.scroll_to_item(target.row, ScrollStrategy::Top);
        } else {
            let row_height = ui::grid_row_height(cx);
            let mut offset = list.offset();
            let top = row_height * target.row as f32;
            let bottom = top + row_height;
            let start = -offset.y;
            if top < start {
                offset.y = -top;
                list.set_offset(offset);
            } else if bottom > start + bounds.size.height {
                offset.y = -(bottom - bounds.size.height);
                list.set_offset(offset);
            }
        }
        let Some(layout) = self.layout.as_ref() else {
            return;
        };
        let Some(data) = layout.data_column(target.col) else {
            return;
        };
        let viewport = self.hscroll.bounds().size.width;
        if viewport <= px(0.) {
            return;
        }
        let scale = cx.theme().fonts.mono_scale();
        let cell_left = layout.left_of(target.col, scale);
        let left = if target.col == 0 { px(0.) } else { cell_left };
        let right = cell_left + layout.scaled_width(data, scale);
        let mut offset = self.hscroll.offset();
        let start = -offset.x;
        if left < start {
            offset.x = -left;
            self.hscroll.set_offset(offset);
        } else if right > start + viewport {
            offset.x = -(right - viewport).min(left);
            self.hscroll.set_offset(offset);
        }
    }
}
