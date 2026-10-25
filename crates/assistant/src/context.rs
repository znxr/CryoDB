use domain::{Connection, ObjectKind, SchemaObject};
use ui::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ContextKind {
    Table,
    Results,
    Schema,
    File,
}

impl ContextKind {
    pub fn icon(self) -> IconName {
        match self {
            Self::Table => IconName::Table2,
            Self::Results => IconName::Layers,
            Self::Schema => IconName::ListTree,
            Self::File => IconName::Paperclip,
        }
    }

    pub fn color(self) -> Color {
        match self {
            Self::Table => Color::Success,
            Self::Results => Color::Warning,
            Self::Schema | Self::File => Color::Muted,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct ContextChip {
    pub id: u32,
    pub kind: ContextKind,
    pub label: SharedString,
}

#[derive(Default)]
pub(crate) struct ContextState {
    pub chips: Vec<ContextChip>,
    pub hide_connection: bool,
    pub hide_tab: bool,
    next: u32,
}

impl ContextState {
    pub fn contains(&self, kind: ContextKind, label: &str) -> bool {
        self.chips
            .iter()
            .any(|chip| chip.kind == kind && chip.label == label)
    }

    pub fn add(&mut self, kind: ContextKind, label: SharedString) {
        if self.contains(kind, &label) {
            return;
        }
        self.next += 1;
        self.chips.push(ContextChip {
            id: self.next,
            kind,
            label,
        });
    }

    pub fn toggle(&mut self, kind: ContextKind, label: SharedString) {
        if self.contains(kind, &label) {
            self.chips
                .retain(|chip| !(chip.kind == kind && chip.label == label));
        } else {
            self.add(kind, label);
        }
    }

    pub fn remove(&mut self, id: u32) {
        self.chips.retain(|chip| chip.id != id);
    }

    pub fn clear(&mut self) {
        self.chips.clear();
        self.hide_connection = false;
        self.hide_tab = false;
    }
}

pub(crate) fn queryable(connection: &Connection, limit: usize) -> Vec<&SchemaObject> {
    let mut out = Vec::new();
    collect(&connection.objects, &mut out, limit);
    out
}

pub(crate) fn queryable_objects(connection: &Connection, limit: usize) -> Vec<SharedString> {
    queryable(connection, limit)
        .into_iter()
        .map(|object| SharedString::from(object.name.to_string()))
        .collect()
}

fn collect<'a>(objects: &'a [SchemaObject], out: &mut Vec<&'a SchemaObject>, limit: usize) {
    for object in objects {
        if out.len() >= limit {
            return;
        }
        if object.kind.is_queryable() {
            out.push(object);
        } else if object.kind != ObjectKind::Column {
            collect(&object.children, out, limit);
        }
    }
}
