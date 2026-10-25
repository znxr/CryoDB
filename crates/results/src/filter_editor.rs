use gpui::{
    DismissEvent, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Subscription, WeakEntity,
};
use ui::prelude::*;

use crate::{
    ResultsView,
    filters::{FilterChip, FilterOp},
};

const WIDTH: Pixels = px(320.);

pub(crate) struct FilterEditor {
    view: WeakEntity<ResultsView>,
    id: usize,
    column: SharedString,
    op: FilterOp,
    input: Entity<TextInput>,
    _subscription: Subscription,
}

impl EventEmitter<DismissEvent> for FilterEditor {}

impl Focusable for FilterEditor {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl FilterEditor {
    pub(crate) fn new(
        view: WeakEntity<ResultsView>,
        chip: &FilterChip,
        cx: &mut Context<Self>,
    ) -> Self {
        let text = chip.text().to_owned();
        let input = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder("Value — use % as a wildcard with LIKE")
                .mono()
                .compact()
                .with_text(text)
        });
        let subscription = cx.subscribe(&input, |this, _, event: &TextInputEvent, cx| {
            if *event == TextInputEvent::Submitted {
                this.apply(cx);
            }
        });
        Self {
            view,
            id: chip.id,
            column: chip.name.clone(),
            op: chip.op,
            input,
            _subscription: subscription,
        }
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        let value = self.input.read(cx).text().to_owned();
        let (id, op) = (self.id, self.op);
        self.view
            .update(cx, |this, cx| this.update_filter(id, op, value, cx))
            .ok();
        cx.emit(DismissEvent);
    }

    fn set_op(&mut self, op: FilterOp, window: &mut Window, cx: &mut Context<Self>) {
        self.op = op;
        self.input.read(cx).focus(window);
        cx.notify();
    }
}

impl Render for FilterEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let takes_value = self.op.takes_value();
        let ops: Vec<AnyElement> = FilterOp::ALL
            .into_iter()
            .enumerate()
            .map(|(ix, op)| {
                Button::new(("filter-op", ix), op.symbol())
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Ghost)
                    .selected(op == self.op)
                    .on_click(cx.listener(move |this, _, window, cx| this.set_op(op, window, cx)))
                    .into_any_element()
            })
            .collect();

        div()
            .id("filter-editor")
            .occlude()
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(DismissEvent);
                }
            }))
            .child(
                Popover::new()
                    .title(format!("Filter · {}", self.column))
                    .width(WIDTH)
                    .child(
                        v_flex()
                            .gap_2()
                            .child(h_flex().gap_0p5().flex_wrap().children(ops))
                            .child(
                                div()
                                    .when(!takes_value, |this| this.opacity(0.5))
                                    .child(self.input.clone()),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .justify_between()
                                    .child(
                                        Label::new(if takes_value {
                                            "Enter to apply · Esc to cancel"
                                        } else {
                                            "No value needed · Enter to apply"
                                        })
                                        .size(LabelSize::XSmall)
                                        .color(Color::Placeholder),
                                    )
                                    .child(
                                        Button::new("filter-apply", "Apply")
                                            .size(ButtonSize::Compact)
                                            .style(ButtonStyle::Filled)
                                            .on_click(cx.listener(|this, _, _, cx| this.apply(cx))),
                                    ),
                            ),
                    ),
            )
    }
}
