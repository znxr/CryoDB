use std::collections::BTreeSet;

use domain::{NotificationLevel, NotificationSeed};
use gpui::{App, Context, Entity, EventEmitter, Global, SharedString};

const SEEDED_UNREAD: u32 = 3;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct NotificationId(pub u32);

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Notification {
    pub id: NotificationId,
    pub level: NotificationLevel,
    pub title: SharedString,
    pub body: SharedString,
    pub source: SharedString,
    pub age: SharedString,
    pub created_at: Option<i64>,
    pub read: bool,
    pub muted: bool,
}

impl Notification {
    pub fn age_label(&self) -> SharedString {
        match self.created_at {
            Some(created) => SharedString::from(
                crate::relative_time(created, chrono::Utc::now().timestamp()).to_string(),
            ),
            None => self.age.clone(),
        }
    }

    pub fn counts_as_unread(&self) -> bool {
        !self.read && !self.muted
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NotificationEvent {
    Added(NotificationId),
    Changed,
}

pub struct NotificationCenter {
    items: Vec<Notification>,
    muted: BTreeSet<SharedString>,
    next_id: u32,
}

struct GlobalNotificationCenter(Entity<NotificationCenter>);

impl Global for GlobalNotificationCenter {}

impl EventEmitter<NotificationEvent> for NotificationCenter {}

impl Default for NotificationCenter {
    fn default() -> Self {
        Self::new()
    }
}

impl NotificationCenter {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            muted: BTreeSet::new(),
            next_id: 1,
        }
    }

    pub fn seeded(seeds: &[NotificationSeed]) -> Self {
        let items: Vec<Notification> = seeds
            .iter()
            .zip(1..)
            .map(|(seed, id)| Notification {
                id: NotificationId(id),
                level: seed.level,
                title: SharedString::from(seed.title),
                body: SharedString::from(seed.body),
                source: SharedString::from(seed.source),
                age: SharedString::from(seed.age),
                created_at: None,
                read: id > SEEDED_UNREAD,
                muted: false,
            })
            .collect();
        let next_id = items.len() as u32 + 1;
        Self {
            items,
            muted: BTreeSet::new(),
            next_id,
        }
    }

    pub fn global(cx: &App) -> Entity<NotificationCenter> {
        cx.global::<GlobalNotificationCenter>().0.clone()
    }

    pub fn try_global(cx: &App) -> Option<Entity<NotificationCenter>> {
        cx.try_global::<GlobalNotificationCenter>()
            .map(|global| global.0.clone())
    }

    pub fn set_global(center: Entity<NotificationCenter>, cx: &mut App) {
        cx.set_global(GlobalNotificationCenter(center));
    }

    pub fn items(&self) -> &[Notification] {
        &self.items
    }

    pub fn get(&self, id: NotificationId) -> Option<&Notification> {
        self.items.iter().find(|notification| notification.id == id)
    }

    pub fn unread_count(&self) -> usize {
        self.items
            .iter()
            .filter(|notification| notification.counts_as_unread())
            .count()
    }

    pub fn is_muted(&self, source: &str) -> bool {
        self.muted.contains(source)
    }

    pub fn muted_sources(&self) -> impl Iterator<Item = &SharedString> {
        self.muted.iter()
    }

    pub fn muted_count(&self) -> usize {
        self.muted.len()
    }

    pub fn set_muted(&mut self, source: SharedString, muted: bool, cx: &mut Context<Self>) {
        let changed = if muted {
            self.muted.insert(source.clone())
        } else {
            self.muted.remove(&source)
        };
        if !changed {
            return;
        }
        for notification in &mut self.items {
            if notification.source == source {
                notification.muted = muted;
            }
        }
        self.changed(cx);
    }

    pub fn unmute_all(&mut self, cx: &mut Context<Self>) {
        if self.muted.is_empty() {
            return;
        }
        self.muted.clear();
        for notification in &mut self.items {
            notification.muted = false;
        }
        self.changed(cx);
    }

    pub fn push(
        &mut self,
        level: NotificationLevel,
        title: impl Into<SharedString>,
        body: impl Into<SharedString>,
        source: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> NotificationId {
        let id = NotificationId(self.next_id);
        self.next_id += 1;
        let source = source.into();
        let muted = self.is_muted(&source);
        self.items.insert(
            0,
            Notification {
                id,
                level,
                title: title.into(),
                body: body.into(),
                source,
                age: SharedString::from("now"),
                created_at: Some(chrono::Utc::now().timestamp()),
                read: false,
                muted,
            },
        );
        cx.emit(NotificationEvent::Added(id));
        cx.notify();
        id
    }

    pub fn mark_read(&mut self, id: NotificationId, cx: &mut Context<Self>) {
        let Some(notification) = self
            .items
            .iter_mut()
            .find(|notification| notification.id == id && !notification.read)
        else {
            return;
        };
        notification.read = true;
        self.changed(cx);
    }

    pub fn mark_unread(&mut self, id: NotificationId, cx: &mut Context<Self>) {
        let Some(notification) = self
            .items
            .iter_mut()
            .find(|notification| notification.id == id && notification.read)
        else {
            return;
        };
        notification.read = false;
        self.changed(cx);
    }

    pub fn mark_all_read(&mut self, cx: &mut Context<Self>) {
        if self.items.iter().all(|notification| notification.read) {
            return;
        }
        for notification in &mut self.items {
            notification.read = true;
        }
        self.changed(cx);
    }

    pub fn dismiss(&mut self, id: NotificationId, cx: &mut Context<Self>) {
        let before = self.items.len();
        self.items.retain(|notification| notification.id != id);
        if self.items.len() != before {
            self.changed(cx);
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        self.items.clear();
        self.changed(cx);
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(NotificationEvent::Changed);
        cx.notify();
    }
}
