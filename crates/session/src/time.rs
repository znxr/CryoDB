use i18n::{t, tf};
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone};
use domain::HistoryDay;

pub fn now_unix() -> i64 {
    storage::now_unix()
}

pub fn clock_time() -> Arc<str> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let now = Local::now();
    format!("{}.{:03}", now.format("%H:%M:%S"), elapsed.subsec_millis()).into()
}

fn local(timestamp: i64) -> Option<DateTime<Local>> {
    Local.timestamp_opt(timestamp, 0).single()
}

fn day_gap(timestamp: i64, now: i64) -> Option<i64> {
    let (then, now) = (local(timestamp)?, local(now)?);
    Some(
        now.date_naive()
            .signed_duration_since(then.date_naive())
            .num_days(),
    )
}

pub fn history_day(timestamp: i64, now: i64) -> HistoryDay {
    match day_gap(timestamp, now) {
        Some(..=0) => HistoryDay::Today,
        Some(1) => HistoryDay::Yesterday,
        Some(gap) if gap < 7 && same_week(timestamp, now) => HistoryDay::ThisWeek,
        _ => HistoryDay::Older,
    }
}

fn same_week(timestamp: i64, now: i64) -> bool {
    let (Some(then), Some(now)) = (local(timestamp), local(now)) else {
        return false;
    };
    let week = |date: NaiveDate| date.iso_week();
    week(then.date_naive()) == week(now.date_naive())
}

pub fn clock_label(timestamp: i64) -> Arc<str> {
    local(timestamp)
        .map(|time| time.format("%H:%M").to_string())
        .unwrap_or_default()
        .into()
}

pub fn history_time_label(timestamp: i64, now: i64) -> Arc<str> {
    let elapsed = now - timestamp;
    if history_day(timestamp, now) == HistoryDay::Today && (0..3_600).contains(&elapsed) {
        return relative_time(timestamp, now);
    }
    clock_label(timestamp)
}

pub fn relative_time(timestamp: i64, now: i64) -> Arc<str> {
    let elapsed = now - timestamp;
    let label = match elapsed {
        ..60 => String::from(t("now")),
        60..3_600 => tf("{} min ago", &[&(elapsed / 60)]),
        _ => match day_gap(timestamp, now) {
            Some(..=0) => tf("{} h ago", &[&(elapsed / 3_600)]),
            Some(1) => String::from(t("Yesterday")),
            Some(gap) if gap < 7 => tf("{} days ago", &[&gap]),
            _ => match (local(timestamp), local(now)) {
                (Some(then), Some(now)) if then.year() == now.year() => {
                    then.format("%b %-d").to_string()
                }
                (Some(then), _) => then.format("%b %-d, %Y").to_string(),
                _ => String::new(),
            },
        },
    };
    label.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> i64 {
        Local
            .with_ymd_and_hms(year, month, day, hour, minute, 0)
            .single()
            .unwrap()
            .timestamp()
    }

    #[test]
    fn relative_labels() {
        let now = at(2026, 10, 22, 15, 0);
        assert_eq!(&*relative_time(now - 10, now), "now");
        assert_eq!(&*relative_time(now - 5 * 60, now), "5 min ago");
        assert_eq!(&*relative_time(at(2026, 10, 22, 12, 0), now), "3 h ago");
        assert_eq!(&*relative_time(at(2026, 10, 21, 23, 0), now), "Yesterday");
        assert_eq!(&*relative_time(at(2026, 10, 19, 9, 0), now), "3 days ago");
        assert_eq!(&*relative_time(at(2026, 10, 2, 9, 0), now), "Oct 2");
        assert_eq!(&*relative_time(at(2025, 3, 2, 9, 0), now), "Mar 2, 2025");
        assert_eq!(&*relative_time(now + 30, now), "now");
    }

    #[test]
    fn history_grouping_uses_calendar_days() {
        let now = at(2026, 10, 22, 15, 0);
        assert_eq!(history_day(at(2026, 10, 22, 0, 5), now), HistoryDay::Today);
        assert_eq!(
            history_day(at(2026, 10, 21, 23, 59), now),
            HistoryDay::Yesterday
        );
        assert_eq!(
            history_day(at(2026, 10, 19, 10, 0), now),
            HistoryDay::ThisWeek
        );
        assert_eq!(history_day(at(2026, 10, 12, 10, 0), now), HistoryDay::Older);
        assert_eq!(&*history_time_label(now - 120, now), "2 min ago");
        assert_eq!(&*history_time_label(at(2026, 10, 22, 9, 7), now), "09:07");
    }
}
