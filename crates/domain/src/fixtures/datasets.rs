use std::{borrow::Cow, sync::Arc, time::Duration};

use crate::{Column, ColumnType, ResultSet, Value};

const NOW: i64 = 1_792_834_200;

const FIRST_NAMES: &[&str] = &[
    "Ada",
    "Linus",
    "Grace",
    "Alan",
    "Margaret",
    "Dennis",
    "Barbara",
    "Ken",
    "Frances",
    "Edsger",
    "Radia",
    "Donald",
    "Sofia",
    "Mateo",
    "Lucía",
    "Hugo",
    "Valentina",
    "Diego",
    "Camila",
    "Tomás",
];

const LAST_NAMES: &[&str] = &[
    "Lovelace", "Torvalds", "Hopper", "Turing", "Hamilton", "Ritchie", "Liskov", "Thompson",
    "Allen", "Dijkstra", "Perlman", "Knuth", "Navarro", "Rojas", "Herrera", "Castillo", "Vargas",
    "Morales", "Ortega", "Silva",
];

const DOMAINS: &[&str] = &[
    "acme.io",
    "globex.com",
    "initech.dev",
    "umbrella.co",
    "hooli.xyz",
];
const COUNTRIES: &[&str] = &[
    "US", "DE", "ES", "MX", "BR", "JP", "FR", "GB", "CA", "AR", "CL", "CO",
];
const PLANS: &[&str] = &[
    "free",
    "starter",
    "pro",
    "pro",
    "starter",
    "enterprise",
    "free",
];
const ORDER_STATUS: &[&str] = &[
    "paid",
    "paid",
    "shipped",
    "pending",
    "paid",
    "refunded",
    "cancelled",
];
const CURRENCIES: &[&str] = &["USD", "USD", "EUR", "MXN", "GBP"];
const EVENT_NAMES: &[&str] = &["page_view", "page_view", "page_view", "signup", "purchase"];
const PATHS: &[&str] = &[
    "/",
    "/pricing",
    "/docs/getting-started",
    "/docs/drivers/postgres",
    "/blog/introducing-cryo",
    "/checkout",
    "/settings/billing",
];
const METADATA: &[&str] = &[
    r#"{"source":"ads","beta":true}"#,
    r#"{"source":"organic"}"#,
    r#"{"referrer":"github","seats":5}"#,
    r#"{"source":"partner","tier":"gold"}"#,
];

struct Synthetic {
    columns: Vec<Column>,
    rows: usize,
    elapsed: Duration,
    statement: &'static str,
    cell: fn(usize, usize) -> Value,
}

impl ResultSet for Synthetic {
    fn columns(&self) -> &[Column] {
        &self.columns
    }

    fn row_count(&self) -> usize {
        self.rows
    }

    fn value(&self, row: usize, column: usize) -> Value {
        (self.cell)(row, column)
    }

    fn elapsed(&self) -> Duration {
        self.elapsed
    }

    fn statement(&self) -> &str {
        self.statement
    }
}

pub fn users() -> Arc<dyn ResultSet> {
    Arc::new(Synthetic {
        columns: vec![
            Column::new("id", ColumnType::BigInt).primary_key(),
            Column::new("email", ColumnType::Text),
            Column::new("full_name", ColumnType::Text),
            Column::new("country", ColumnType::Text),
            Column::new("plan", ColumnType::Enum),
            Column::new("mrr", ColumnType::Decimal),
            Column::new("active", ColumnType::Boolean),
            Column::new("created_at", ColumnType::Timestamp),
            Column::new("last_seen_at", ColumnType::Timestamp).nullable(),
            Column::new("metadata", ColumnType::Json).nullable(),
        ],
        rows: 12_480,
        elapsed: Duration::from_millis(38),
        statement: "SELECT * FROM public.users ORDER BY created_at DESC",
        cell: user_cell,
    })
}

pub fn orders() -> Arc<dyn ResultSet> {
    Arc::new(Synthetic {
        columns: vec![
            Column::new("id", ColumnType::BigInt).primary_key(),
            Column::new("user_id", ColumnType::BigInt),
            Column::new("status", ColumnType::Enum),
            Column::new("total", ColumnType::Decimal),
            Column::new("currency", ColumnType::Text),
            Column::new("items", ColumnType::Integer),
            Column::new("placed_at", ColumnType::Timestamp),
            Column::new("shipped_at", ColumnType::Timestamp).nullable(),
        ],
        rows: 184_302,
        elapsed: Duration::from_millis(121),
        statement: "SELECT * FROM public.orders ORDER BY placed_at DESC",
        cell: order_cell,
    })
}

pub fn events() -> Arc<dyn ResultSet> {
    Arc::new(Synthetic {
        columns: vec![
            Column::new("ts", ColumnType::Timestamp),
            Column::new("event", ColumnType::Enum),
            Column::new("user_id", ColumnType::BigInt),
            Column::new("path", ColumnType::Text),
            Column::new("duration_ms", ColumnType::Integer),
            Column::new("country", ColumnType::Text),
            Column::new("session_id", ColumnType::Uuid),
        ],
        rows: 50_000,
        elapsed: Duration::from_millis(212),
        statement: "SELECT … FROM analytics.events WHERE ts >= now() - INTERVAL 1 HOUR",
        cell: event_cell,
    })
}

pub fn cohorts() -> Arc<dyn ResultSet> {
    Arc::new(Synthetic {
        columns: vec![
            Column::new("cohort", ColumnType::Text),
            Column::new("plan", ColumnType::Enum),
            Column::new("customers", ColumnType::BigInt),
            Column::new("mrr", ColumnType::Decimal),
            Column::new("avg_ltv", ColumnType::Decimal),
            Column::new("churn_pct", ColumnType::Decimal),
        ],
        rows: 48,
        elapsed: Duration::from_millis(64),
        statement: "WITH cohorts AS (…) SELECT … GROUP BY 1, 2",
        cell: cohort_cell,
    })
}

pub fn dataset_for(object: &str) -> Arc<dyn ResultSet> {
    match object {
        "orders" | "charges" | "order_items" | "invoices" => orders(),
        "events" | "pageviews" | "raw_events" | "hourly_rollup" => events(),
        "revenue_by_month" | "daily_metrics" | "daily" => cohorts(),
        _ => users(),
    }
}

fn user_cell(row: usize, column: usize) -> Value {
    let first = pick(FIRST_NAMES, row, 1);
    let last = pick(LAST_NAMES, row, 2);
    let plan = pick(PLANS, row, 3);
    let created = NOW - row as i64 * 2_137 - (hash(row, 4) % 1_800) as i64;
    match column {
        0 => Value::Int(48_210 - row as i64),
        1 => owned(format!(
            "{}.{}@{}",
            first.to_lowercase(),
            last.to_lowercase(),
            pick(DOMAINS, row, 5)
        )),
        2 => owned(format!("{first} {last}")),
        3 => text(pick(COUNTRIES, row, 6)),
        4 => text(plan),
        5 => Value::Float(match plan {
            "free" => 0.0,
            "starter" => 19.0,
            "pro" => 49.0 + (hash(row, 7) % 4) as f64 * 10.0,
            _ => 499.0 + (hash(row, 7) % 30) as f64 * 25.0,
        }),
        6 => Value::Bool(!hash(row, 8).is_multiple_of(7)),
        7 => owned(timestamp(created)),
        8 if hash(row, 9).is_multiple_of(5) => Value::Null,
        8 => owned(timestamp(created + (hash(row, 10) % 900_000) as i64)),
        9 if hash(row, 11).is_multiple_of(3) => Value::Null,
        9 => text(pick(METADATA, row, 12)),
        _ => Value::Null,
    }
}

fn order_cell(row: usize, column: usize) -> Value {
    let status = pick(ORDER_STATUS, row, 1);
    let placed = NOW - row as i64 * 173 - (hash(row, 2) % 120) as i64;
    match column {
        0 => Value::Int(905_118 - row as i64),
        1 => Value::Int(36_000 + (hash(row, 3) % 12_000) as i64),
        2 => text(status),
        3 => Value::Float((hash(row, 4) % 48_000) as f64 / 100.0 + 4.99),
        4 => text(pick(CURRENCIES, row, 5)),
        5 => Value::Int(1 + (hash(row, 6) % 9) as i64),
        6 => owned(timestamp(placed)),
        7 if matches!(status, "shipped" | "paid") && hash(row, 7).is_multiple_of(2) => {
            owned(timestamp(placed + 86_400 + (hash(row, 8) % 172_800) as i64))
        }
        7 => Value::Null,
        _ => Value::Null,
    }
}

fn event_cell(row: usize, column: usize) -> Value {
    match column {
        0 => owned(timestamp(NOW - (row as i64 * 72) / 1_000)),
        1 => text(pick(EVENT_NAMES, row, 1)),
        2 => Value::Int(36_000 + (hash(row, 2) % 12_000) as i64),
        3 => text(pick(PATHS, row, 3)),
        4 => Value::Int(40 + (hash(row, 4) % 2_400) as i64),
        5 => text(pick(COUNTRIES, row, 5)),
        6 => owned(uuid(row)),
        _ => Value::Null,
    }
}

fn cohort_cell(row: usize, column: usize) -> Value {
    const COHORT_PLANS: [&str; 4] = ["enterprise", "pro", "starter", "free"];
    let month = row / 4;
    let plan = COHORT_PLANS[row % 4];
    let customers = 40 + (hash(row, 1) % 900) as i64;
    let price = match plan {
        "enterprise" => 640.0,
        "pro" => 59.0,
        "starter" => 19.0,
        _ => 0.0,
    };
    match column {
        0 => {
            let total = 2026 * 12 + 9 - month as i64;
            owned(format!("{}-{:02}", total / 12, total % 12 + 1))
        }
        1 => text(plan),
        2 => Value::Int(customers),
        3 => Value::Float((customers as f64 * price * 100.0).round() / 100.0),
        4 => Value::Float(
            (price * (6.0 + (hash(row, 2) % 600) as f64 / 100.0) * 100.0).round() / 100.0,
        ),
        5 => Value::Float((hash(row, 3) % 180) as f64 / 10.0),
        _ => Value::Null,
    }
}

fn text(value: &'static str) -> Value {
    Value::Text(Cow::Borrowed(value))
}

fn owned(value: String) -> Value {
    Value::Text(Cow::Owned(value))
}

fn pick(items: &'static [&'static str], row: usize, salt: u64) -> &'static str {
    items[(hash(row, salt) % items.len() as u64) as usize]
}

fn hash(row: usize, salt: u64) -> u64 {
    let mut x = (row as u64).wrapping_add(salt.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn uuid(row: usize) -> String {
    let a = hash(row, 21);
    let b = hash(row, 22);
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        a >> 32,
        (a >> 16) & 0xffff,
        a & 0x0fff,
        (b >> 48) & 0x3fff | 0x8000,
        b & 0xffff_ffff_ffff
    )
}

fn timestamp(secs: i64) -> String {
    let (year, month, day) = civil_from_days(secs.div_euclid(86_400));
    let rem = secs.rem_euclid(86_400);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        rem / 3_600,
        rem % 3_600 / 60,
        rem % 60
    )
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}
