use std::rc::Rc;

use domain::ResultSet;
use gpui::{Pixels, px};

use crate::format;

pub(crate) const GUTTER: Pixels = px(60.);
pub(crate) const MIN_WIDTH: Pixels = px(56.);
const CHAR_WIDTH: f32 = 7.4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SortDirection {
    Ascending,
    Descending,
}

#[derive(Clone, Debug)]
pub(crate) struct ColumnLayout {
    pub widths: Vec<Pixels>,
    pub hidden: Vec<bool>,
    pub pinned: Vec<bool>,
    pub sort: Option<(usize, SortDirection)>,
    pub visible: Rc<[usize]>,
}

impl ColumnLayout {
    pub fn new(result: &dyn ResultSet) -> Self {
        let columns = result.columns();
        let mut layout = Self {
            widths: columns.iter().map(format::column_width).collect(),
            hidden: vec![false; columns.len()],
            pinned: vec![false; columns.len()],
            sort: None,
            visible: Rc::from([]),
        };
        layout.refresh_visible();
        layout
    }

    pub fn refresh_visible(&mut self) {
        let shown = (0..self.hidden.len()).filter(|ix| !self.hidden[*ix]);
        let (pinned, rest): (Vec<usize>, Vec<usize>) = shown.partition(|ix| self.is_pinned(*ix));
        self.visible = pinned.into_iter().chain(rest).collect();
    }

    pub fn is_pinned(&self, column: usize) -> bool {
        self.pinned.get(column).copied().unwrap_or(false)
    }

    pub fn toggle_pin(&mut self, column: usize) {
        if let Some(pinned) = self.pinned.get_mut(column) {
            *pinned = !*pinned;
            self.refresh_visible();
        }
    }

    pub fn width(&self, column: usize) -> Pixels {
        self.widths.get(column).copied().unwrap_or(MIN_WIDTH)
    }

    pub fn scaled_width(&self, column: usize, scale: f32) -> Pixels {
        self.width(column) * scale
    }

    pub fn total_width(&self, scale: f32) -> Pixels {
        self.visible
            .iter()
            .fold(GUTTER, |sum, ix| sum + self.width(*ix))
            * scale
    }

    pub fn left_of(&self, display: usize, scale: f32) -> Pixels {
        self.visible
            .iter()
            .take(display)
            .fold(GUTTER, |sum, ix| sum + self.width(*ix))
            * scale
    }

    pub fn data_column(&self, display: usize) -> Option<usize> {
        self.visible.get(display).copied()
    }

    pub fn hide(&mut self, column: usize) -> bool {
        if self.visible.len() <= 1 || column >= self.hidden.len() {
            return false;
        }
        self.hidden[column] = true;
        self.refresh_visible();
        true
    }

    pub fn show_all(&mut self) {
        self.hidden.iter_mut().for_each(|hidden| *hidden = false);
        self.refresh_visible();
    }

    pub fn hidden_count(&self) -> usize {
        self.hidden.iter().filter(|hidden| **hidden).count()
    }
}

pub(crate) fn fit_width(result: &dyn ResultSet, column: usize) -> Pixels {
    let Some(meta) = result.columns().get(column) else {
        return MIN_WIDTH;
    };
    let header = (meta.name.chars().count() + meta.type_label().len()) as f32 * CHAR_WIDTH + 64.;
    let longest = (0..result.row_count().min(200))
        .map(|row| {
            format::cell(meta, result.value(row, column))
                .text
                .chars()
                .count()
        })
        .max()
        .unwrap_or(0);
    let body = longest as f32 * CHAR_WIDTH + 24.;
    px(header.max(body).clamp(56., 640.))
}
