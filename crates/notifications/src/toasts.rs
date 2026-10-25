use std::time::{Duration, Instant};

use domain_ui::notification_icon;
use gpui::{Subscription, Timer};
use session::{Notification, NotificationCenter, NotificationEvent, NotificationId};
use ui::{ProgressBar, prelude::*};

use crate::{menu, popover, state};

const LIFETIME: Duration = Duration::from_millis(4500);
const TICK: Duration = Duration::from_millis(50);
const MAX_TOASTS: usize = 3;
const TOAST_WIDTH: Pixels = px(340.);

struct Toast {
    notification: Notification,
    elapsed: Duration,
    hovered: bool,
}

pub struct ToastStack {
    toasts: Vec<Toast>,
    ticking: bool,
    last_tick: Instant,
    _subscription: Subscription,
}

impl ToastStack {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let center = NotificationCenter::global(cx);
        let subscription =
            cx.subscribe(
                &center,
                |this, _, event: &NotificationEvent, cx| match event {
                    NotificationEvent::Added(id) => this.push(*id, cx),
                    NotificationEvent::Changed => this.prune(cx),
                },
            );
        Self {
            toasts: Vec::new(),
            ticking: false,
            last_tick: Instant::now(),
            _subscription: subscription,
        }
    }

    fn push(&mut self, id: NotificationId, cx: &mut Context<Self>) {
        if state::is_popover_open(cx) {
            return;
        }
        let Some(notification) = NotificationCenter::global(cx).read(cx).get(id).cloned() else {
            return;
        };
        if notification.muted {
            return;
        }
        self.toasts.push(Toast {
            notification,
            elapsed: Duration::ZERO,
            hovered: false,
        });
        if self.toasts.len() > MAX_TOASTS {
            let overflow = self.toasts.len() - MAX_TOASTS;
            self.toasts.drain(..overflow);
        }
        self.ensure_ticker(cx);
        cx.notify();
    }

    fn prune(&mut self, cx: &mut Context<Self>) {
        let center = NotificationCenter::global(cx);
        let center = center.read(cx);
        let before = self.toasts.len();
        self.toasts.retain(|toast| {
            center
                .get(toast.notification.id)
                .is_some_and(|notification| notification.counts_as_unread())
        });
        if self.toasts.len() != before {
            cx.notify();
        }
    }

    pub(crate) fn remove(&mut self, id: NotificationId, cx: &mut Context<Self>) {
        self.toasts.retain(|toast| toast.notification.id != id);
        cx.notify();
    }

    pub(crate) fn remove_source(&mut self, source: &str, cx: &mut Context<Self>) {
        self.toasts
            .retain(|toast| toast.notification.source.as_ref() != source);
        cx.notify();
    }

    fn set_hovered(&mut self, id: NotificationId, hovered: bool, cx: &mut Context<Self>) {
        if let Some(toast) = self
            .toasts
            .iter_mut()
            .find(|toast| toast.notification.id == id)
            && toast.hovered != hovered
        {
            toast.hovered = hovered;
            cx.notify();
        }
    }

    fn ensure_ticker(&mut self, cx: &mut Context<Self>) {
        if self.ticking {
            return;
        }
        self.ticking = true;
        self.last_tick = Instant::now();
        cx.spawn(async move |this, cx| {
            loop {
                Timer::after(TICK).await;
                match this.update(cx, |this, cx| this.tick(cx)) {
                    Ok(true) => {}
                    _ => break,
                }
            }
        })
        .detach();
    }

    fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let now = Instant::now();
        let delta = now.saturating_duration_since(self.last_tick);
        self.last_tick = now;
        for toast in &mut self.toasts {
            if !toast.hovered {
                toast.elapsed += delta;
            }
        }
        self.toasts.retain(|toast| toast.elapsed < LIFETIME);
        if state::is_popover_open(cx) {
            self.toasts.clear();
        }
        cx.notify();
        if self.toasts.is_empty() {
            self.ticking = false;
            return false;
        }
        true
    }

    fn open(&mut self, id: NotificationId, window: &mut Window, cx: &mut Context<Self>) {
        self.remove(id, cx);
        state::mark_read(id, cx);
        popover::open(Some(id), window, cx);
    }

    fn render_toast(&self, toast: &Toast, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let notification = &toast.notification;
        let id = notification.id;
        let (icon, color) = notification_icon(notification.level);
        let tint = color.hsla(cx);
        let remaining = 1. - toast.elapsed.as_secs_f32() / LIFETIME.as_secs_f32();
        let toasts = cx.entity().downgrade();
        let menu_item = notification.clone();

        v_flex()
            .id(("toast", id.0 as usize))
            .w(TOAST_WIDTH)
            .occlude()
            .cursor_pointer()
            .font_ui(cx)
            .elevation_1(cx)
            .overflow_hidden()
            .hover(|style| style.border_color(colors.border_focused))
            .on_hover(
                cx.listener(move |this, hovered: &bool, _, cx| this.set_hovered(id, *hovered, cx)),
            )
            .on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| this.open(id, window, cx)),
            )
            .context_menu(move |menu, _, _| menu::toast_menu(menu, &menu_item, &toasts))
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap_2p5()
                    .pl_3()
                    .pr_1p5()
                    .py_2p5()
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(26.))
                            .rounded_md()
                            .bg(tint.opacity(0.14))
                            .child(Icon::new(icon).size(IconSize::Small).color(color)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .ellipsis()
                                    .text_size(LabelSize::Default.px())
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(colors.text)
                                    .child(notification.title.clone()),
                            )
                            .child(
                                div()
                                    .text_size(LabelSize::Small.px())
                                    .text_color(colors.text_muted)
                                    .line_clamp(2)
                                    .child(notification.body.clone()),
                            )
                            .child(
                                Label::new(format!(
                                    "{} \u{b7} {}",
                                    notification.source, notification.age
                                ))
                                .size(LabelSize::XSmall)
                                .color(Color::Placeholder),
                            ),
                    )
                    .child(
                        IconButton::new(("toast-close", id.0 as usize), IconName::Close)
                            .size(ButtonSize::Compact)
                            .icon_size(IconSize::XSmall)
                            .tooltip("Close")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.remove(id, cx);
                            })),
                    ),
            )
            .child(ProgressBar::new(remaining).color(color).height(px(2.)))
            .into_any_element()
    }
}

impl Render for ToastStack {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.toasts.is_empty() {
            return div().into_any_element();
        }
        let cards: Vec<AnyElement> = self
            .toasts
            .iter()
            .map(|toast| self.render_toast(toast, cx))
            .collect();
        v_flex()
            .gap_2()
            .items_end()
            .children(cards)
            .into_any_element()
    }
}
