use std::{future::Future, time::Duration};

use sqlx::{Decode, MySql, Row, Type, mysql::MySqlRow};

use crate::error::DbError;

pub(crate) const METADATA_TIMEOUT: Duration = Duration::from_secs(15);

pub(crate) async fn bounded<T>(
    operation: &'static str,
    future: impl Future<Output = Result<T, DbError>>,
) -> Result<T, DbError> {
    tokio::time::timeout(METADATA_TIMEOUT, future)
        .await
        .unwrap_or_else(|_| Err(DbError::timeout(operation, METADATA_TIMEOUT)))
}

pub(crate) fn my_text(row: &MySqlRow, index: usize) -> String {
    row.try_get_unchecked::<Option<String>, _>(index)
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub(crate) fn my_opt_text(row: &MySqlRow, index: usize) -> Option<String> {
    row.try_get_unchecked::<Option<String>, _>(index)
        .ok()
        .flatten()
}

pub(crate) fn my_number<T>(row: &MySqlRow, index: usize) -> Option<T>
where
    T: for<'r> Decode<'r, MySql> + Type<MySql>,
{
    row.try_get_unchecked::<Option<T>, _>(index).ok().flatten()
}
