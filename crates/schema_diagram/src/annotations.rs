use std::collections::BTreeMap;

use gpui::{Hsla, rgb};
use serde::{Deserialize, Serialize};

pub const AREA_HEADER: f32 = 26.;
pub const HANDLE: f32 = 14.;
pub const MIN_W: f32 = 120.;
pub const MIN_H: f32 = 60.;

pub const COLORS: [(&str, u32); 6] = [
    ("Violet", 0x8b5cf6),
    ("Blue", 0x3b82f6),
    ("Green", 0x10b981),
    ("Amber", 0xf59e0b),
    ("Rose", 0xf43f5e),
    ("Gray", 0x94a3b8),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationKind {
    Area,
    Note,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    pub kind: AnnotationKind,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    #[serde(default)]
    pub color: u8,
    #[serde(default)]
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewDoc {
    #[serde(default)]
    pub annotations: Vec<Annotation>,
    #[serde(default)]
    pub hidden: Vec<String>,
}

pub type NotesStore = BTreeMap<String, ViewDoc>;

pub const VIEW_SEPARATOR: char = '#';

pub fn view_names(base: &str, keys: impl Iterator<Item = String>) -> Vec<String> {
    let prefix = format!("{base}{VIEW_SEPARATOR}");
    let mut names: Vec<String> = keys
        .filter_map(|key| key.strip_prefix(&prefix).map(str::to_string))
        .filter(|name| !name.is_empty())
        .collect();
    names.sort();
    names.dedup();
    names
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Move,
    Resize,
}

impl Annotation {
    pub fn new(kind: AnnotationKind, x: f32, y: f32) -> Self {
        let (w, h) = match kind {
            AnnotationKind::Area => (520., 340.),
            AnnotationKind::Note => (220., 110.),
        };
        Self {
            kind,
            x: (x - w / 2.).round(),
            y: (y - h / 2.).round(),
            w,
            h,
            color: match kind {
                AnnotationKind::Area => 0,
                AnnotationKind::Note => 3,
            },
            text: String::new(),
        }
    }

    pub fn hsla(&self) -> Hsla {
        let (_, hex) = COLORS[usize::from(self.color) % COLORS.len()];
        rgb(hex).into()
    }

    pub fn hex(&self) -> String {
        let (_, hex) = COLORS[usize::from(self.color) % COLORS.len()];
        format!("#{hex:06x}")
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<Part> {
        let inside = x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h;
        if !inside {
            return None;
        }
        if x >= self.x + self.w - HANDLE && y >= self.y + self.h - HANDLE {
            return Some(Part::Resize);
        }
        match self.kind {
            AnnotationKind::Note => Some(Part::Move),
            AnnotationKind::Area if y <= self.y + AREA_HEADER => Some(Part::Move),
            AnnotationKind::Area => None,
        }
    }
}

pub fn hit(annotations: &[Annotation], x: f32, y: f32) -> Option<(usize, Part)> {
    let of = |kind: AnnotationKind| {
        annotations
            .iter()
            .enumerate()
            .rev()
            .filter(move |(_, note)| note.kind == kind)
    };
    of(AnnotationKind::Note)
        .chain(of(AnnotationKind::Area))
        .find_map(|(ix, note)| note.hit(x, y).map(|part| (ix, part)))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn svg_areas(annotations: &[Annotation], shift: impl Fn(f32, f32) -> (f32, f32)) -> String {
    let mut out = String::new();
    for note in annotations
        .iter()
        .filter(|note| note.kind == AnnotationKind::Area)
    {
        let (x, y) = shift(note.x, note.y);
        let color = note.hex();
        out.push_str(&format!(
            "<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"10\" fill=\"{color}\" fill-opacity=\"0.08\" stroke=\"{color}\" stroke-opacity=\"0.6\"/>\n<text x=\"{:.1}\" y=\"{:.1}\" font-weight=\"600\" fill=\"{color}\">{}</text>\n",
            note.w,
            note.h,
            x + 12.,
            y + 18.,
            escape(&note.text)
        ));
    }
    out
}

pub fn svg_notes(annotations: &[Annotation], shift: impl Fn(f32, f32) -> (f32, f32)) -> String {
    let mut out = String::new();
    for note in annotations
        .iter()
        .filter(|note| note.kind == AnnotationKind::Note)
    {
        let (x, y) = shift(note.x, note.y);
        let color = note.hex();
        out.push_str(&format!(
            "<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"6\" fill=\"{color}\" fill-opacity=\"0.18\" stroke=\"{color}\" stroke-opacity=\"0.7\"/>\n",
            note.w, note.h
        ));
        for (line, text) in note.text.lines().enumerate().take(20) {
            out.push_str(&format!(
                "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"#1d1d29\">{}</text>\n",
                x + 10.,
                y + 20. + line as f32 * 16.,
                escape(text)
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_move_only_from_the_header() {
        let area = Annotation::new(AnnotationKind::Area, 300., 200.);
        assert_eq!(area.hit(area.x + 10., area.y + 5.), Some(Part::Move));
        assert_eq!(area.hit(area.x + 10., area.y + 100.), None);
        assert_eq!(
            area.hit(area.x + area.w - 2., area.y + area.h - 2.),
            Some(Part::Resize)
        );
        let note = Annotation::new(AnnotationKind::Note, 300., 200.);
        assert_eq!(note.hit(note.x + 10., note.y + 60.), Some(Part::Move));
    }

    #[test]
    fn lists_named_views() {
        let keys = [
            "1:public",
            "1:public#Billing",
            "1:public#Auth",
            "2:public#Other",
        ]
        .into_iter()
        .map(String::from);
        assert_eq!(view_names("1:public", keys), vec!["Auth", "Billing"]);
    }

    #[test]
    fn notes_win_over_areas() {
        let area = Annotation::new(AnnotationKind::Area, 300., 200.);
        let note = Annotation::new(AnnotationKind::Note, 300., area.y + 13. + 55.);
        let all = vec![area, note.clone()];
        assert_eq!(hit(&all, note.x + 5., note.y + 5.), Some((1, Part::Move)));
    }
}
