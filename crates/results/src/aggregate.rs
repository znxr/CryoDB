use domain::ResultSet;
use gpui::SharedString;

use crate::{
    columns::ColumnLayout,
    format::{self, thousands},
    rows::RowView,
    selection::Selection,
};

pub(crate) const SUMMARY_CAP: usize = 100_000;

#[derive(Clone, Debug)]
pub(crate) struct Summary {
    pub text: SharedString,
    pub numeric: bool,
}

impl Summary {
    fn counts(text: String) -> Self {
        Self {
            text: text.into(),
            numeric: false,
        }
    }
}

fn plural(count: usize, one: &str, many: &'static str) -> String {
    if count == 1 {
        one.to_string()
    } else {
        ui::tf(many, &[&thousands(count)])
    }
}

pub(crate) fn summarize(
    result: &dyn ResultSet,
    layout: &ColumnLayout,
    rows: &RowView,
    selection: &Selection,
) -> Summary {
    let visible = layout.visible.len();
    let cells = selection.cell_count(visible);
    let counts = ui::tf(
        "{} · {} selected",
        &[
            &plural(cells, ui::t("1 cell"), "{} cells"),
            &plural(selection.row_count(), ui::t("1 row"), "{} rows"),
        ],
    );
    if cells > SUMMARY_CAP {
        return Summary::counts(ui::tf("Selection too large · {}", &[&counts]));
    }

    let columns = result.columns();
    let numeric = |display: usize| {
        layout.data_column(display).filter(|col| {
            columns
                .get(*col)
                .is_some_and(|column| column.ty.is_numeric())
        })
    };
    let range_numeric: Vec<usize> = selection.cols().filter_map(numeric).collect();
    let all_numeric: Vec<usize> = (0..visible).filter_map(numeric).collect();
    let mut count = 0usize;
    let mut sum = 0.0f64;
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    for (row, full) in selection.row_iter() {
        if row >= rows.len {
            break;
        }
        let data_row = rows.data_row(row);
        let cols = if full { &all_numeric } else { &range_numeric };
        for col in cols {
            if let Some(value) = format::numeric(&result.value(data_row, *col)) {
                count += 1;
                sum += value;
                min = min.min(value);
                max = max.max(value);
            }
        }
    }

    if count == 0 {
        return Summary::counts(counts);
    }
    let text = ui::tf(
        "Count {} · Sum {} · Avg {} · Min {} · Max {}",
        &[
            &thousands(count),
            &format::number(sum),
            &format::number(sum / count as f64),
            &format::number(min),
            &format::number(max),
        ],
    );
    Summary {
        text: text.into(),
        numeric: true,
    }
}
