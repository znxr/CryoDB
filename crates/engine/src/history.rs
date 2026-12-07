use std::time::Duration;

use db::{DbError, StatementOutcome};
use storage::{HistoryStatus, NewHistoryEntry};

fn outcome_rows(outcome: &StatementOutcome) -> Option<u64> {
    outcome
        .rows()
        .map(|rows| domain::ResultSet::row_count(rows.as_ref()) as u64)
        .or_else(|| outcome.rows_affected())
}

fn history_status(error: Option<&DbError>) -> HistoryStatus {
    match error {
        None => HistoryStatus::Success,
        Some(error) if error.is_cancelled() => HistoryStatus::Cancelled,
        Some(_) => HistoryStatus::Failed,
    }
}

pub fn history_entries(
    connection_id: u32,
    sql: &str,
    result: &Result<Vec<StatementOutcome>, DbError>,
    database: Option<String>,
    started_at: i64,
    elapsed: Duration,
) -> Vec<NewHistoryEntry> {
    let millis = |duration: Duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
    match result {
        Ok(outcomes) => {
            let mut offset = Duration::ZERO;
            outcomes
                .iter()
                .map(|outcome| {
                    let entry = NewHistoryEntry {
                        connection_id,
                        database: database.clone(),
                        statement: outcome.statement.to_string(),
                        started_at: started_at + i64::try_from(offset.as_secs()).unwrap_or(0),
                        duration_ms: millis(outcome.elapsed),
                        rows: outcome_rows(outcome),
                        status: history_status(outcome.error()),
                        error: outcome.error().map(ToString::to_string),
                    };
                    offset += outcome.elapsed;
                    entry
                })
                .collect()
        }
        Err(DbError::EmptyQuery) => Vec::new(),
        Err(error) => vec![NewHistoryEntry {
            connection_id,
            database,
            statement: sql.trim().to_string(),
            started_at,
            duration_ms: millis(elapsed),
            rows: None,
            status: history_status(Some(error)),
            error: Some(error.to_string()),
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_script_failures_become_one_history_entry() {
        let result: Result<Vec<StatementOutcome>, DbError> = Err(DbError::Closed);
        let entries = history_entries(
            3,
            " SELECT 1 ",
            &result,
            Some("main".into()),
            100,
            Duration::from_millis(12),
        );
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].statement, "SELECT 1");
        assert_eq!(entries[0].status, HistoryStatus::Failed);
        assert_eq!(entries[0].duration_ms, 12);
        let empty: Result<Vec<StatementOutcome>, DbError> = Err(DbError::EmptyQuery);
        assert!(history_entries(3, "", &empty, None, 0, Duration::ZERO).is_empty());
        let cancelled: Result<Vec<StatementOutcome>, DbError> = Err(DbError::Cancelled);
        assert_eq!(
            history_entries(3, "x", &cancelled, None, 0, Duration::ZERO)[0].status,
            HistoryStatus::Cancelled
        );
    }
}
