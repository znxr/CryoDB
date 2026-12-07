use gpui::{App, Global};

use crate::entry::{PaletteEntry, Section};

const MAX_RECENT: usize = 3;

#[derive(Default)]
struct RecentPicks(Vec<PaletteEntry>);

impl Global for RecentPicks {}

pub(crate) fn record(entry: &PaletteEntry, cx: &mut App) {
    let picks = &mut cx.default_global::<RecentPicks>().0;
    picks.retain(|pick| pick.key != entry.key);
    picks.insert(0, entry.in_section(Section::Recent));
    picks.truncate(MAX_RECENT);
}

pub(crate) fn remove(key: &str, cx: &mut App) {
    if cx.has_global::<RecentPicks>() {
        cx.global_mut::<RecentPicks>()
            .0
            .retain(|pick| pick.key.as_ref() != key);
    }
}

pub(crate) fn entries(cx: &App) -> Vec<PaletteEntry> {
    cx.try_global::<RecentPicks>()
        .map(|picks| picks.0.clone())
        .unwrap_or_default()
}

pub(crate) fn clear(cx: &mut App) {
    if cx.has_global::<RecentPicks>() {
        cx.global_mut::<RecentPicks>().0.clear();
    }
}
