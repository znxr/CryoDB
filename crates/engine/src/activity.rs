use std::collections::HashMap;

use domain::{DriverKind, ResultSet, Value};

use crate::edits::string_literal;

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Activity {
    pub id: String,
    pub user: String,
    pub database: String,
    pub client: String,
    pub state: String,
    pub seconds: Option<f64>,
    pub blocked_by: Vec<String>,
    pub wait: String,
    pub query: String,
    pub own: bool,
}

impl Activity {
    pub fn is_active(&self) -> bool {
        self.seconds.is_some() && !self.state.eq_ignore_ascii_case("idle")
    }
}

const POSTGRES: &str = "SELECT pid::text AS id, COALESCE(usename, '') AS usr, \
COALESCE(datname, '') AS db, \
TRIM(COALESCE(application_name, '') || ' ' || COALESCE(host(client_addr), '')) AS client, \
COALESCE(state, '') AS state, \
(CASE WHEN state = 'active' THEN EXTRACT(EPOCH FROM clock_timestamp() - query_start) \
WHEN state LIKE 'idle in transaction%' THEN EXTRACT(EPOCH FROM clock_timestamp() - xact_start) \
END)::float8 AS seconds, \
COALESCE(array_to_string(pg_blocking_pids(pid), ','), '') AS blocked_by, \
COALESCE(wait_event_type || ': ' || wait_event, '') AS wait, \
COALESCE(query, '') AS query, \
(pid = pg_backend_pid()) AS own \
FROM pg_stat_activity WHERE backend_type = 'client backend' \
ORDER BY (state = 'active') DESC, seconds DESC NULLS LAST, pid";

const MYSQL: &str = "SELECT CAST(p.ID AS CHAR) AS id, p.USER AS usr, COALESCE(p.DB, '') AS db, \
COALESCE(p.HOST, '') AS client, \
CASE WHEN p.COMMAND = 'Sleep' THEN 'idle' ELSE LOWER(p.COMMAND) END AS state, \
CASE WHEN p.COMMAND = 'Sleep' THEN NULL ELSE CAST(p.TIME AS DOUBLE) END AS seconds, \
'' AS blocked_by, COALESCE(p.STATE, '') AS wait, COALESCE(p.INFO, '') AS query, \
CASE WHEN p.ID = CONNECTION_ID() THEN 1 ELSE 0 END AS own \
FROM information_schema.PROCESSLIST p WHERE p.COMMAND <> 'Daemon' ORDER BY (p.COMMAND = 'Sleep'), p.TIME DESC, p.ID";

const MYSQL_BLOCKING: &str = "SELECT CAST(waiting_pid AS CHAR) AS id, \
CAST(blocking_pid AS CHAR) AS blocked_by FROM sys.innodb_lock_waits";

const SQL_SERVER: &str = "SELECT CAST(s.session_id AS VARCHAR(12)) AS id, s.login_name AS usr, \
COALESCE(DB_NAME(s.database_id), '') AS db, \
LTRIM(COALESCE(s.program_name, '') + ' ' + COALESCE(s.host_name, '')) AS client, \
COALESCE(r.status, s.status) AS state, \
CASE WHEN r.session_id IS NULL THEN NULL ELSE CAST(r.total_elapsed_time AS FLOAT) / 1000 END AS seconds, \
CASE WHEN COALESCE(r.blocking_session_id, 0) = 0 THEN '' \
ELSE CAST(r.blocking_session_id AS VARCHAR(12)) END AS blocked_by, \
COALESCE(r.wait_type, '') AS wait, COALESCE(t.text, '') AS query, \
CASE WHEN s.session_id = @@SPID THEN 1 ELSE 0 END AS own \
FROM sys.dm_exec_sessions s \
LEFT JOIN sys.dm_exec_requests r ON r.session_id = s.session_id \
OUTER APPLY sys.dm_exec_sql_text(r.sql_handle) t \
WHERE s.is_user_process = 1 ORDER BY seconds DESC, s.session_id";

const CLICKHOUSE: &str = "SELECT query_id AS id, user AS usr, current_database AS db, \
concat(client_name, ' ', toString(address)) AS client, 'active' AS state, \
toFloat64(elapsed) AS seconds, '' AS blocked_by, '' AS wait, query, \
if(query_id = queryID(), 1, 0) AS own FROM system.processes ORDER BY elapsed DESC";

pub fn activity_query(driver: DriverKind) -> Option<&'static str> {
    match driver {
        DriverKind::Postgres => Some(POSTGRES),
        DriverKind::MySql | DriverKind::MariaDb => Some(MYSQL),
        DriverKind::SqlServer => Some(SQL_SERVER),
        DriverKind::ClickHouse => Some(CLICKHOUSE),
        _ => None,
    }
}

pub fn blocking_query(driver: DriverKind) -> Option<&'static str> {
    matches!(driver, DriverKind::MySql | DriverKind::MariaDb).then_some(MYSQL_BLOCKING)
}

pub fn supports_activity(driver: DriverKind) -> bool {
    activity_query(driver).is_some()
}

fn numeric_id(id: &str) -> Option<&str> {
    (!id.is_empty() && id.len() <= 12 && id.bytes().all(|byte| byte.is_ascii_digit())).then_some(id)
}

pub fn cancel_sql(driver: DriverKind, id: &str) -> Option<String> {
    match driver {
        DriverKind::Postgres => Some(format!("SELECT pg_cancel_backend({})", numeric_id(id)?)),
        DriverKind::MySql | DriverKind::MariaDb => Some(format!("KILL QUERY {}", numeric_id(id)?)),
        DriverKind::ClickHouse => Some(format!(
            "KILL QUERY WHERE query_id = {}",
            string_literal(driver, id)
        )),
        _ => None,
    }
}

pub fn kill_sql(driver: DriverKind, id: &str) -> Option<String> {
    match driver {
        DriverKind::Postgres => Some(format!("SELECT pg_terminate_backend({})", numeric_id(id)?)),
        DriverKind::MySql | DriverKind::MariaDb => {
            Some(format!("KILL CONNECTION {}", numeric_id(id)?))
        }
        DriverKind::SqlServer => Some(format!("KILL {}", numeric_id(id)?)),
        _ => None,
    }
}

fn text(value: Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(flag) => flag.to_string(),
        Value::Int(number) => number.to_string(),
        Value::Float(number) => number.to_string(),
        Value::Text(text) => text.trim().to_string(),
    }
}

fn flag(value: Value) -> bool {
    match value {
        Value::Bool(flag) => flag,
        Value::Int(number) => number != 0,
        Value::Float(number) => number != 0.,
        Value::Text(text) => matches!(text.trim(), "1" | "t" | "true" | "TRUE"),
        Value::Null => false,
    }
}

fn seconds(value: Value) -> Option<f64> {
    match value {
        Value::Int(number) => Some(number as f64),
        Value::Float(number) => Some(number),
        Value::Text(text) => text.trim().parse().ok(),
        _ => None,
    }
    .filter(|seconds: &f64| seconds.is_finite())
    .map(|seconds| seconds.max(0.))
}

fn id_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty() && *id != "0")
        .map(str::to_string)
        .collect()
}

fn column_index(rows: &dyn ResultSet) -> HashMap<String, usize> {
    rows.columns()
        .iter()
        .enumerate()
        .map(|(index, column)| (column.name.to_ascii_lowercase(), index))
        .collect()
}

pub fn parse_activity(rows: &dyn ResultSet) -> Vec<Activity> {
    let index = column_index(rows);
    let at = |row: usize, name: &str| {
        index
            .get(name)
            .map_or(Value::Null, |column| rows.value(row, *column))
    };
    (0..rows.row_count())
        .map(|row| Activity {
            id: text(at(row, "id")),
            user: text(at(row, "usr")),
            database: text(at(row, "db")),
            client: text(at(row, "client")),
            state: text(at(row, "state")),
            seconds: seconds(at(row, "seconds")),
            blocked_by: id_list(&text(at(row, "blocked_by"))),
            wait: text(at(row, "wait")),
            query: text(at(row, "query")),
            own: flag(at(row, "own")),
        })
        .filter(|activity| !activity.id.is_empty())
        .collect()
}

pub fn merge_blocking(activity: &mut [Activity], rows: &dyn ResultSet) {
    let index = column_index(rows);
    let (Some(id), Some(blocked_by)) = (index.get("id"), index.get("blocked_by")) else {
        return;
    };
    for row in 0..rows.row_count() {
        let waiting = text(rows.value(row, *id));
        let blocking = text(rows.value(row, *blocked_by));
        if let Some(entry) = activity.iter_mut().find(|entry| entry.id == waiting)
            && !blocking.is_empty()
            && !entry.blocked_by.contains(&blocking)
        {
            entry.blocked_by.push(blocking);
        }
    }
}

pub fn duration_label(seconds: f64) -> String {
    let total = seconds.max(0.);
    if total < 1. {
        format!("{:.0} ms", total * 1000.)
    } else if total < 60. {
        format!("{total:.1} s")
    } else if total < 3600. {
        format!("{}m {:02}s", (total / 60.) as u64, (total % 60.) as u64)
    } else if total < 86_400. {
        format!(
            "{}h {:02}m",
            (total / 3600.) as u64,
            ((total % 3600.) / 60.) as u64
        )
    } else {
        format!(
            "{}d {:02}h",
            (total / 86_400.) as u64,
            ((total % 86_400.) / 3600.) as u64
        )
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use domain::{Column, ColumnType};

    use super::*;

    struct Rows {
        columns: Vec<Column>,
        rows: Vec<Vec<Value>>,
    }

    impl ResultSet for Rows {
        fn columns(&self) -> &[Column] {
            &self.columns
        }

        fn row_count(&self) -> usize {
            self.rows.len()
        }

        fn value(&self, row: usize, column: usize) -> Value {
            self.rows[row][column].clone()
        }

        fn elapsed(&self) -> Duration {
            Duration::ZERO
        }

        fn statement(&self) -> &str {
            ""
        }
    }

    fn rows(names: &[&str], rows: Vec<Vec<Value>>) -> Rows {
        Rows {
            columns: names
                .iter()
                .map(|name| Column::new(name, ColumnType::Text))
                .collect(),
            rows,
        }
    }

    fn text_value(text: &str) -> Value {
        Value::Text(text.to_string().into())
    }

    #[test]
    fn rows_are_read_by_column_name() {
        let data = rows(
            &[
                "ID",
                "usr",
                "db",
                "client",
                "state",
                "seconds",
                "blocked_by",
                "wait",
                "query",
                "own",
            ],
            vec![
                vec![
                    text_value("41"),
                    text_value("ada"),
                    text_value("shop"),
                    text_value("psql 10.0.0.2"),
                    text_value("active"),
                    Value::Float(12.5),
                    text_value("7, 9"),
                    text_value("Lock: transactionid"),
                    text_value("UPDATE t SET a = 1"),
                    Value::Bool(false),
                ],
                vec![
                    text_value("7"),
                    text_value("bob"),
                    Value::Null,
                    Value::Null,
                    text_value("idle"),
                    Value::Null,
                    text_value(""),
                    Value::Null,
                    Value::Null,
                    Value::Int(1),
                ],
            ],
        );
        let parsed = parse_activity(&data);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].blocked_by, vec!["7", "9"]);
        assert_eq!(parsed[0].seconds, Some(12.5));
        assert!(parsed[0].is_active());
        assert!(parsed[1].own);
        assert!(!parsed[1].is_active());
        assert!(parsed[1].blocked_by.is_empty());
    }

    #[test]
    fn lock_waits_are_merged_once() {
        let mut activity = vec![
            Activity {
                id: String::from("5"),
                ..Activity::default()
            },
            Activity {
                id: String::from("6"),
                ..Activity::default()
            },
        ];
        let waits = rows(
            &["id", "blocked_by"],
            vec![
                vec![text_value("6"), text_value("5")],
                vec![text_value("6"), text_value("5")],
                vec![text_value("99"), text_value("5")],
            ],
        );
        merge_blocking(&mut activity, &waits);
        assert!(activity[0].blocked_by.is_empty());
        assert_eq!(activity[1].blocked_by, vec!["5"]);
    }

    #[test]
    fn kill_statements_only_take_safe_ids() {
        assert_eq!(
            cancel_sql(DriverKind::Postgres, "123").as_deref(),
            Some("SELECT pg_cancel_backend(123)")
        );
        assert_eq!(
            kill_sql(DriverKind::MariaDb, "8").as_deref(),
            Some("KILL CONNECTION 8")
        );
        assert_eq!(
            kill_sql(DriverKind::SqlServer, "52").as_deref(),
            Some("KILL 52")
        );
        assert_eq!(cancel_sql(DriverKind::SqlServer, "52"), None);
        for bad in ["", "1; DROP TABLE t", "1 OR 1=1", "-1", "9999999999999"] {
            assert_eq!(kill_sql(DriverKind::Postgres, bad), None, "{bad}");
            assert_eq!(cancel_sql(DriverKind::MySql, bad), None, "{bad}");
        }
        assert_eq!(
            cancel_sql(DriverKind::ClickHouse, "a'b").as_deref(),
            Some("KILL QUERY WHERE query_id = 'a''b'")
        );
        assert_eq!(kill_sql(DriverKind::Sqlite, "1"), None);
        assert!(!supports_activity(DriverKind::Sqlite));
        assert!(supports_activity(DriverKind::MySql));
    }

    #[test]
    fn durations_read_naturally() {
        assert_eq!(duration_label(0.25), "250 ms");
        assert_eq!(duration_label(12.34), "12.3 s");
        assert_eq!(duration_label(125.), "2m 05s");
        assert_eq!(duration_label(3_725.), "1h 02m");
        assert_eq!(duration_label(90_000.), "1d 01h");
    }
}
