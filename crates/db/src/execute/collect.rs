use domain::Value;
use futures::{Stream, TryStreamExt};
use sqlx::{Either, mysql::MySqlRow, postgres::PgRow, sqlite::SqliteRow};

use crate::{decode, result::ColumnInfo};

pub(crate) trait Layout<R>: Sized {
    fn of(row: &R) -> Self;
    fn decode(&self, row: &R) -> Box<[Value]>;
    fn into_columns(self) -> Vec<ColumnInfo>;
}

impl Layout<PgRow> for decode::postgres::Layout {
    fn of(row: &PgRow) -> Self {
        Self::of(row)
    }

    fn decode(&self, row: &PgRow) -> Box<[Value]> {
        self.row(row)
    }

    fn into_columns(self) -> Vec<ColumnInfo> {
        self.columns
    }
}

impl Layout<MySqlRow> for decode::mysql::Layout {
    fn of(row: &MySqlRow) -> Self {
        Self::of(row)
    }

    fn decode(&self, row: &MySqlRow) -> Box<[Value]> {
        self.row(row)
    }

    fn into_columns(self) -> Vec<ColumnInfo> {
        self.columns
    }
}

pub(crate) struct SqliteLayout(Vec<ColumnInfo>);

impl Layout<SqliteRow> for SqliteLayout {
    fn of(row: &SqliteRow) -> Self {
        Self(decode::sqlite::columns(row))
    }

    fn decode(&self, row: &SqliteRow) -> Box<[Value]> {
        decode::sqlite::row(row, &self.0)
    }

    fn into_columns(self) -> Vec<ColumnInfo> {
        self.0
    }
}

#[derive(Default)]
pub(crate) struct Collected {
    pub(crate) columns: Option<Vec<ColumnInfo>>,
    pub(crate) rows: Vec<Box<[Value]>>,
    pub(crate) affected: u64,
    pub(crate) truncated: bool,
}

pub(crate) async fn collect<Q, R, L, S>(
    mut stream: S,
    limit: Option<usize>,
    affected: impl Fn(&Q) -> u64,
) -> Result<Collected, sqlx::Error>
where
    L: Layout<R>,
    S: Stream<Item = Result<Either<Q, R>, sqlx::Error>> + Unpin,
{
    let mut layout: Option<L> = None;
    let mut collected = Collected::default();
    while let Some(item) = stream.try_next().await? {
        match item {
            Either::Left(result) => collected.affected += affected(&result),
            Either::Right(row) => {
                let layout = layout.get_or_insert_with(|| L::of(&row));
                if limit.is_some_and(|limit| collected.rows.len() >= limit) {
                    collected.truncated = true;
                    break;
                }
                collected.rows.push(layout.decode(&row));
            }
        }
    }
    collected.columns = layout.map(L::into_columns);
    Ok(collected)
}
