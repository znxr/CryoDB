use std::{collections::HashMap, sync::Arc};

use domain::{ChartSeries, ResultSet, Value};

pub(crate) const MAX_GROUPS: usize = 500;
pub(crate) const MAX_SERIES: usize = 12;
const LABEL_CHARS: usize = 48;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Aggregate {
    None,
    Sum,
    Average,
    Count,
    Min,
    Max,
}

impl Aggregate {
    pub const ALL: [Self; 6] = [
        Self::None,
        Self::Sum,
        Self::Average,
        Self::Count,
        Self::Min,
        Self::Max,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "Each row",
            Self::Sum => "Sum",
            Self::Average => "Average",
            Self::Count => "Count",
            Self::Min => "Minimum",
            Self::Max => "Maximum",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct PivotSpec {
    pub label: usize,
    pub value: usize,
    pub split: Option<usize>,
    pub aggregate: Aggregate,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct Pivot {
    pub labels: Vec<Arc<str>>,
    pub series: Vec<ChartSeries>,
    pub truncated: bool,
    pub skipped: usize,
}

#[derive(Clone, Copy, Default)]
struct Cell {
    sum: f64,
    count: usize,
    min: f64,
    max: f64,
}

impl Cell {
    fn add(&mut self, value: f64) {
        if self.count == 0 {
            self.min = value;
            self.max = value;
        } else {
            self.min = self.min.min(value);
            self.max = self.max.max(value);
        }
        self.sum += value;
        self.count += 1;
    }

    fn result(&self, aggregate: Aggregate) -> f64 {
        match aggregate {
            Aggregate::None | Aggregate::Sum => self.sum,
            Aggregate::Average if self.count > 0 => self.sum / self.count as f64,
            Aggregate::Average => 0.,
            Aggregate::Count => self.count as f64,
            Aggregate::Min => self.min,
            Aggregate::Max => self.max,
        }
    }
}

fn label(value: Value) -> Arc<str> {
    let text = match value {
        Value::Null => String::from("NULL"),
        Value::Bool(flag) => flag.to_string(),
        Value::Int(number) => number.to_string(),
        Value::Float(number) => number.to_string(),
        Value::Text(text) => text.lines().next().unwrap_or_default().to_string(),
    };
    match text.char_indices().nth(LABEL_CHARS) {
        Some((index, _)) => Arc::from(format!("{}…", &text[..index])),
        None => Arc::from(text),
    }
}

pub(crate) fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Int(number) => Some(*number as f64),
        Value::Float(number) => Some(*number),
        Value::Bool(flag) => Some(f64::from(u8::from(*flag))),
        Value::Text(text) => text.trim().parse::<f64>().ok(),
        Value::Null => None,
    }
    .filter(|number| number.is_finite())
}

fn slot(index: &mut HashMap<Arc<str>, usize>, names: &mut Vec<Arc<str>>, name: Arc<str>) -> usize {
    *index.entry(name.clone()).or_insert_with(|| {
        names.push(name);
        names.len() - 1
    })
}

pub(crate) fn pivot(
    result: &dyn ResultSet,
    rows: impl Iterator<Item = usize>,
    spec: &PivotSpec,
) -> Pivot {
    let columns = result.columns();
    if spec.label >= columns.len() || spec.value >= columns.len() {
        return Pivot::default();
    }
    let split = spec.split.filter(|column| *column < columns.len());
    let value_name: Arc<str> = match spec.aggregate {
        Aggregate::Count => Arc::from("count"),
        _ => Arc::from(columns[spec.value].name.as_ref()),
    };
    let mut out = Pivot::default();
    let mut label_index: HashMap<Arc<str>, usize> = HashMap::new();
    let mut series_index: HashMap<Arc<str>, usize> = HashMap::new();
    let mut series_names: Vec<Arc<str>> = Vec::new();
    let mut cells: Vec<Vec<Cell>> = Vec::new();
    let other: Arc<str> = Arc::from(ui::t("Other"));
    for row in rows {
        let counted = spec.aggregate == Aggregate::Count;
        let value = match number(&result.value(row, spec.value)) {
            Some(value) => value,
            None if counted => 0.,
            None => {
                out.skipped += 1;
                continue;
            }
        };
        let name = label(result.value(row, spec.label));
        let group = if spec.aggregate == Aggregate::None {
            if out.labels.len() >= MAX_GROUPS {
                out.truncated = true;
                break;
            }
            out.labels.push(name);
            out.labels.len() - 1
        } else {
            if !label_index.contains_key(&name) && out.labels.len() >= MAX_GROUPS {
                out.truncated = true;
                continue;
            }
            slot(&mut label_index, &mut out.labels, name)
        };
        let series_name = match split {
            Some(column) => {
                let name = label(result.value(row, column));
                if !series_index.contains_key(&name) && series_names.len() >= MAX_SERIES - 1 {
                    other.clone()
                } else {
                    name
                }
            }
            None => value_name.clone(),
        };
        let series = slot(&mut series_index, &mut series_names, series_name);
        if cells.len() <= series {
            cells.resize(series + 1, Vec::new());
        }
        if cells[series].len() <= group {
            cells[series].resize(group + 1, Cell::default());
        }
        cells[series][group].add(value);
    }
    let groups = out.labels.len();
    out.series = series_names
        .into_iter()
        .zip(cells)
        .map(|(name, mut cells)| {
            cells.resize(groups, Cell::default());
            ChartSeries {
                name,
                values: cells
                    .iter()
                    .map(|cell| cell.result(spec.aggregate))
                    .collect(),
            }
        })
        .collect();
    out
}

pub(crate) fn pivot_text(pivot: &Pivot, label: &str) -> String {
    let mut lines = vec![
        std::iter::once(label.to_string())
            .chain(pivot.series.iter().map(|series| series.name.to_string()))
            .collect::<Vec<_>>()
            .join("\t"),
    ];
    for (row, name) in pivot.labels.iter().enumerate() {
        lines.push(
            std::iter::once(name.to_string())
                .chain(
                    pivot
                        .series
                        .iter()
                        .map(|series| series.values.get(row).copied().unwrap_or(0.).to_string()),
                )
                .collect::<Vec<_>>()
                .join("\t"),
        );
    }
    lines.join("\n")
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

    fn sales() -> Rows {
        let text = |text: &str| Value::Text(text.to_string().into());
        Rows {
            columns: vec![
                Column::new("region", ColumnType::Text),
                Column::new("year", ColumnType::Integer),
                Column::new("total", ColumnType::Decimal),
            ],
            rows: vec![
                vec![text("north"), Value::Int(2025), Value::Float(10.)],
                vec![text("south"), Value::Int(2025), Value::Float(4.)],
                vec![text("north"), Value::Int(2026), Value::Float(6.)],
                vec![text("north"), Value::Int(2026), Value::Null],
                vec![text("south"), Value::Int(2026), text("oops")],
            ],
        }
    }

    fn spec(aggregate: Aggregate, split: Option<usize>) -> PivotSpec {
        PivotSpec {
            label: 0,
            value: 2,
            split,
            aggregate,
        }
    }

    #[test]
    fn rows_group_by_label_and_keep_their_order() {
        let data = sales();
        let summed = pivot(&data, 0..5, &spec(Aggregate::Sum, None));
        assert_eq!(summed.labels, [Arc::from("north"), Arc::from("south")]);
        assert_eq!(summed.series.len(), 1);
        assert_eq!(summed.series[0].name.as_ref(), "total");
        assert_eq!(summed.series[0].values, [16., 4.]);
        assert_eq!(summed.skipped, 2);
        let counted = pivot(&data, 0..5, &spec(Aggregate::Count, None));
        assert_eq!(counted.series[0].values, [3., 2.]);
        assert_eq!(counted.series[0].name.as_ref(), "count");
        assert_eq!(counted.skipped, 0);
        let average = pivot(&data, 0..5, &spec(Aggregate::Average, None));
        assert_eq!(average.series[0].values, [8., 4.]);
        let each = pivot(&data, 0..5, &spec(Aggregate::None, None));
        assert_eq!(each.labels.len(), 3);
        assert_eq!(each.series[0].values, [10., 4., 6.]);
    }

    #[test]
    fn a_split_column_turns_into_one_series_per_value() {
        let data = sales();
        let crossed = pivot(&data, 0..5, &spec(Aggregate::Sum, Some(1)));
        assert_eq!(crossed.labels.len(), 2);
        let names: Vec<&str> = crossed
            .series
            .iter()
            .map(|series| series.name.as_ref())
            .collect();
        assert_eq!(names, ["2025", "2026"]);
        assert_eq!(crossed.series[0].values, [10., 4.]);
        assert_eq!(crossed.series[1].values, [6., 0.]);
        assert_eq!(
            pivot_text(&crossed, "region"),
            "region\t2025\t2026\nnorth\t10\t6\nsouth\t4\t0"
        );
        let min = pivot(&data, [0, 2].into_iter(), &spec(Aggregate::Min, None));
        assert_eq!(min.series[0].values, [6.]);
    }

    #[test]
    fn groups_and_series_are_capped() {
        let data = Rows {
            columns: vec![
                Column::new("k", ColumnType::Integer),
                Column::new("v", ColumnType::Integer),
            ],
            rows: (0..(MAX_GROUPS as i64 + 20))
                .map(|index| vec![Value::Int(index), Value::Int(1)])
                .collect(),
        };
        let wide = PivotSpec {
            label: 1,
            value: 1,
            split: Some(0),
            aggregate: Aggregate::Sum,
        };
        let crossed = pivot(&data, 0..data.rows.len(), &wide);
        assert_eq!(crossed.series.len(), MAX_SERIES);
        assert_eq!(crossed.series.last().unwrap().name.as_ref(), "Other");
        let tall = PivotSpec {
            label: 0,
            value: 1,
            split: None,
            aggregate: Aggregate::Sum,
        };
        let grouped = pivot(&data, 0..data.rows.len(), &tall);
        assert_eq!(grouped.labels.len(), MAX_GROUPS);
        assert!(grouped.truncated);
        assert_eq!(
            pivot(&data, 0..3, &PivotSpec { label: 9, ..tall }),
            Pivot::default()
        );
    }
}
