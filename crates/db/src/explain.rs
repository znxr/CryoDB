use std::{collections::BTreeMap, sync::Arc};

use domain::{ResultSet, Value};

use crate::result::QueryResult;

#[derive(Clone, Debug)]
pub struct Plan {
    pub text: Arc<str>,
    pub rows: Arc<QueryResult>,
}

pub(crate) fn value_text(value: &Value) -> String {
    match value {
        Value::Null => String::from("NULL"),
        Value::Bool(value) => value.to_string(),
        Value::Int(value) => value.to_string(),
        Value::Float(value) => value.to_string(),
        Value::Text(text) => text.to_string(),
    }
}

pub(crate) fn single_column_text(result: &QueryResult) -> String {
    result
        .rows()
        .iter()
        .filter_map(|row| row.first().map(value_text))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn render_table(result: &QueryResult) -> String {
    let headers: Vec<String> = result
        .columns()
        .iter()
        .map(|c| c.name.to_string())
        .collect();
    let cells: Vec<Vec<String>> = result
        .rows()
        .iter()
        .map(|row| row.iter().map(value_text).collect())
        .collect();
    let widths: Vec<usize> = headers
        .iter()
        .enumerate()
        .map(|(index, header)| {
            cells
                .iter()
                .filter_map(|row| row.get(index))
                .map(|cell| cell.chars().count())
                .chain([header.chars().count()])
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |values: &[String]| {
        values
            .iter()
            .zip(&widths)
            .map(|(value, width)| format!("{value:width$}"))
            .collect::<Vec<_>>()
            .join(" | ")
            .trim_end()
            .to_owned()
    };
    let mut output = vec![line(&headers)];
    output.push(
        widths
            .iter()
            .map(|width| "-".repeat(*width))
            .collect::<Vec<_>>()
            .join("-+-"),
    );
    output.extend(cells.iter().map(|row| line(row)));
    output.join("\n")
}

pub(crate) fn render_sqlite_plan(nodes: &[(i64, i64, String)]) -> String {
    let mut children: BTreeMap<i64, Vec<(i64, &str)>> = BTreeMap::new();
    for (id, parent, detail) in nodes {
        children.entry(*parent).or_default().push((*id, detail));
    }
    fn walk(
        children: &BTreeMap<i64, Vec<(i64, &str)>>,
        parent: i64,
        prefix: &str,
        output: &mut Vec<String>,
    ) {
        let Some(nodes) = children.get(&parent) else {
            return;
        };
        for (position, (id, detail)) in nodes.iter().enumerate() {
            let last = position + 1 == nodes.len();
            output.push(format!(
                "{prefix}{}{detail}",
                if last { "`--" } else { "|--" }
            ));
            let nested = format!("{prefix}{}", if last { "   " } else { "|  " });
            walk(children, *id, &nested, output);
        }
    }
    let mut output = vec![String::from("QUERY PLAN")];
    walk(&children, 0, "", &mut output);
    output.join("\n")
}

#[cfg(test)]
mod tests {
    use std::{borrow::Cow, time::Duration};

    use domain::ColumnType;

    use super::*;
    use crate::result::ColumnInfo;

    #[test]
    fn sqlite_plans_render_as_a_tree() {
        let plan = render_sqlite_plan(&[
            (2, 0, String::from("SCAN users")),
            (
                5,
                0,
                String::from("SEARCH orders USING INDEX idx (user_id=?)"),
            ),
            (7, 5, String::from("USE TEMP B-TREE FOR ORDER BY")),
        ]);
        assert_eq!(
            plan,
            "QUERY PLAN\n|--SCAN users\n`--SEARCH orders USING INDEX idx (user_id=?)\n   `--USE TEMP B-TREE FOR ORDER BY"
        );
    }

    #[test]
    fn tabular_plans_are_aligned() {
        let result = QueryResult::new(
            "EXPLAIN".into(),
            vec![
                ColumnInfo {
                    name: "id".into(),
                    source_type: "INT".into(),
                    ty: ColumnType::Integer,
                },
                ColumnInfo {
                    name: "table".into(),
                    source_type: "TEXT".into(),
                    ty: ColumnType::Text,
                },
            ],
            vec![vec![Value::Int(1), Value::Text(Cow::Borrowed("users"))].into_boxed_slice()],
            Duration::ZERO,
            false,
        );
        assert_eq!(render_table(&result), "id | table\n---+------\n1  | users");
    }
}
