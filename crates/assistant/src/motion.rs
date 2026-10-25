use std::time::{Duration, Instant};

use gpui::{Animation, AnimationElement, AnimationExt, IntoElement};

pub(crate) const MOTION_DURATION: Duration = Duration::from_millis(220);
pub(crate) const GLIDE_DURATION: Duration = Duration::from_millis(340);

pub(crate) fn ease_out_cubic(delta: f32) -> f32 {
    let inverse = 1. - delta.clamp(0., 1.);
    1. - inverse * inverse * inverse
}

pub(crate) fn lerp(from: f32, to: f32, delta: f32) -> f32 {
    from + (to - from) * delta
}

fn progress(started: Option<Instant>, duration: Duration) -> f32 {
    started.map_or(1., |started| {
        (started.elapsed().as_secs_f32() / duration.as_secs_f32()).min(1.)
    })
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Motion {
    pub epoch: usize,
    from: f32,
    to: f32,
    started: Option<Instant>,
}

impl Motion {
    pub fn new(value: f32) -> Self {
        Self {
            epoch: 0,
            from: value,
            to: value,
            started: None,
        }
    }

    pub fn value(&self) -> f32 {
        self.at(ease_out_cubic(progress(self.started, MOTION_DURATION)))
    }

    pub fn at(&self, delta: f32) -> f32 {
        lerp(self.from, self.to, delta)
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    pub fn settled(&self) -> bool {
        progress(self.started, MOTION_DURATION) >= 1.
    }

    pub fn resting_at(&self, value: f32) -> bool {
        self.to == value && self.settled()
    }

    pub fn set(&mut self, target: f32) -> bool {
        if self.to == target {
            return false;
        }
        self.from = self.value();
        self.to = target;
        self.started = Some(Instant::now());
        self.epoch += 1;
        true
    }

    pub fn animate<E: IntoElement + 'static>(
        self,
        id: &'static str,
        element: E,
        animator: impl Fn(E, f32) -> E + 'static,
    ) -> AnimationElement<E> {
        element.with_animation(
            (id, self.epoch),
            Animation::new(MOTION_DURATION).with_easing(ease_out_cubic),
            move |element, delta| animator(element, self.at(delta)),
        )
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Glide {
    pub started: Instant,
    pub from: f32,
}

impl Glide {
    pub fn new(from: f32) -> Self {
        Self {
            started: Instant::now(),
            from,
        }
    }

    pub fn remaining(&self) -> Option<f32> {
        let progress = progress(Some(self.started), GLIDE_DURATION);
        (progress < 1.).then(|| self.from * (1. - ease_out_cubic(progress)))
    }
}
