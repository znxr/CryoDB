pub(crate) mod mysql;
pub(crate) mod postgres;
pub(crate) mod sqlite;

use std::borrow::Cow;

use domain::Value;
use sqlx::types::chrono::{NaiveDateTime, NaiveTime};

pub(crate) fn text(value: impl Into<String>) -> Value {
    Value::Text(Cow::Owned(value.into()))
}

pub(crate) fn lossy(bytes: &[u8]) -> Value {
    text(String::from_utf8_lossy(bytes).into_owned())
}

pub(crate) fn unsigned(value: u64) -> Value {
    i64::try_from(value).map_or_else(|_| text(value.to_string()), Value::Int)
}

pub(crate) fn single(value: f32) -> Value {
    value
        .to_string()
        .parse::<f64>()
        .map_or(Value::Float(f64::from(value)), Value::Float)
}

pub(crate) fn date_time(value: NaiveDateTime) -> String {
    value.format("%Y-%m-%d %H:%M:%S%.f").to_string()
}

pub(crate) fn time(value: NaiveTime) -> String {
    value.format("%H:%M:%S%.f").to_string()
}

#[cfg(test)]
mod tests {
    use sqlx::types::chrono::NaiveDate;

    use super::*;

    #[test]
    fn fractional_seconds_are_only_shown_when_present() {
        let date = NaiveDate::from_ymd_opt(2026, 10, 24).unwrap_or_default();
        let whole = date.and_hms_opt(3, 4, 5).unwrap_or_default();
        let fraction = date.and_hms_micro_opt(3, 4, 5, 120_000).unwrap_or_default();
        assert_eq!(date_time(whole), "2026-10-24 03:04:05");
        assert_eq!(date_time(fraction), "2026-10-24 03:04:05.120");
    }

    #[test]
    fn numbers_keep_their_natural_representation() {
        assert_eq!(single(0.1), Value::Float(0.1));
        assert_eq!(unsigned(7), Value::Int(7));
        assert_eq!(unsigned(u64::MAX), text(u64::MAX.to_string()));
    }
}
