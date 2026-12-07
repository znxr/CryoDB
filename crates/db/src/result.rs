use std::{sync::Arc, time::Duration};

use domain::{Column, ColumnType, ResultSet, Value};

#[derive(Clone, Debug)]
pub struct ColumnInfo {
    pub name: Arc<str>,
    pub source_type: Arc<str>,
    pub ty: ColumnType,
}

#[derive(Debug)]
pub struct QueryResult {
    statement: Arc<str>,
    columns: Vec<Column>,
    source_types: Vec<Arc<str>>,
    rows: Vec<Box<[Value]>>,
    elapsed: Duration,
    truncated: bool,
}

impl QueryResult {
    pub(crate) fn new(
        statement: Arc<str>,
        columns: Vec<ColumnInfo>,
        mut rows: Vec<Box<[Value]>>,
        elapsed: Duration,
        truncated: bool,
    ) -> Self {
        rows.shrink_to_fit();
        let (columns, source_types) = columns
            .into_iter()
            .map(|info| {
                let column = Column::new(&info.name, info.ty).with_source_type(&info.source_type);
                (column, info.source_type)
            })
            .unzip();
        Self {
            statement,
            columns,
            source_types,
            rows,
            elapsed,
            truncated,
        }
    }

    pub(crate) fn set_elapsed(&mut self, elapsed: Duration) {
        self.elapsed = elapsed;
    }

    pub fn rows(&self) -> &[Box<[Value]>] {
        &self.rows
    }

    pub fn row(&self, index: usize) -> Option<&[Value]> {
        self.rows.get(index).map(AsRef::as_ref)
    }

    pub fn cell(&self, row: usize, column: usize) -> Option<&Value> {
        self.rows.get(row)?.get(column)
    }

    pub fn source_types(&self) -> &[Arc<str>] {
        &self.source_types
    }

    pub fn is_truncated(&self) -> bool {
        self.truncated
    }

    pub fn shared(self: &Arc<Self>) -> Arc<dyn ResultSet> {
        self.clone()
    }
}

impl ResultSet for QueryResult {
    fn columns(&self) -> &[Column] {
        &self.columns
    }

    fn row_count(&self) -> usize {
        self.rows.len()
    }

    fn value(&self, row: usize, column: usize) -> Value {
        self.cell(row, column).cloned().unwrap_or(Value::Null)
    }

    fn elapsed(&self) -> Duration {
        self.elapsed
    }

    fn statement(&self) -> &str {
        &self.statement
    }

    fn is_truncated(&self) -> bool {
        self.truncated
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::*;

    #[test]
    fn exposes_rows_through_the_domain_trait() {
        let result = Arc::new(QueryResult::new(
            "SELECT 1".into(),
            vec![ColumnInfo {
                name: "n".into(),
                source_type: "INT4".into(),
                ty: ColumnType::Integer,
            }],
            vec![
                vec![Value::Int(1)].into_boxed_slice(),
                vec![Value::Text(Cow::Owned(String::from("x")))].into_boxed_slice(),
            ],
            Duration::from_millis(3),
            true,
        ));
        let shared = result.shared();
        assert_eq!(shared.row_count(), 2);
        assert_eq!(shared.value(0, 0), Value::Int(1));
        assert_eq!(shared.value(9, 9), Value::Null);
        assert_eq!(&*shared.columns()[0].name, "n");
        assert_eq!(shared.statement(), "SELECT 1");
        assert!(result.is_truncated());
        assert_eq!(&*result.source_types()[0], "INT4");
    }
}
