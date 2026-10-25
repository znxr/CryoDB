use std::{collections::BTreeSet, ops::RangeInclusive};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct CellPos {
    pub row: usize,
    pub col: usize,
}

impl CellPos {
    pub const fn new(row: usize, col: usize) -> Self {
        Self { row, col }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DragMode {
    Cells,
    Rows,
}

#[derive(Clone, Debug)]
pub(crate) struct Selection {
    pub active: CellPos,
    pub head: CellPos,
    pub extra_rows: BTreeSet<usize>,
}

impl Selection {
    pub fn new(active: CellPos, head: CellPos) -> Self {
        Self {
            active,
            head,
            extra_rows: BTreeSet::new(),
        }
    }

    pub fn cell(pos: CellPos) -> Self {
        Self::new(pos, pos)
    }

    pub fn rows(&self) -> RangeInclusive<usize> {
        self.active.row.min(self.head.row)..=self.active.row.max(self.head.row)
    }

    pub fn cols(&self) -> RangeInclusive<usize> {
        self.active.col.min(self.head.col)..=self.active.col.max(self.head.col)
    }

    pub fn in_range(&self, row: usize, col: usize) -> bool {
        self.rows().contains(&row) && self.cols().contains(&col)
    }

    pub fn contains(&self, row: usize, col: usize) -> bool {
        self.in_range(row, col) || self.extra_rows.contains(&row)
    }

    pub fn row_selected(&self, row: usize) -> bool {
        self.rows().contains(&row) || self.extra_rows.contains(&row)
    }

    pub fn is_single(&self) -> bool {
        self.active == self.head && self.extra_rows.is_empty()
    }

    pub fn toggle_row(&mut self, row: usize) {
        if !self.extra_rows.remove(&row) {
            self.extra_rows.insert(row);
        }
    }

    fn extra_outside(&self) -> usize {
        let rows = self.rows();
        self.extra_rows
            .iter()
            .filter(|row| !rows.contains(row))
            .count()
    }

    pub fn row_count(&self) -> usize {
        self.rows().count() + self.extra_outside()
    }

    pub fn cell_count(&self, columns: usize) -> usize {
        let rows = self.rows();
        let range_cols = self.cols().count();
        let inside = self
            .extra_rows
            .iter()
            .filter(|row| rows.contains(row))
            .count();
        rows.count() * range_cols
            + self.extra_outside() * columns
            + inside * columns.saturating_sub(range_cols)
    }

    pub fn row_iter(&self) -> impl Iterator<Item = (usize, bool)> + '_ {
        let rows = self.rows();
        let (start, end) = (*rows.start(), *rows.end());
        self.extra_rows
            .range(..start)
            .map(|row| (*row, true))
            .chain(rows.map(|row| (row, self.extra_rows.contains(&row))))
            .chain(
                self.extra_rows
                    .range(end.saturating_add(1)..)
                    .map(|row| (*row, true)),
            )
    }
}
