use domain::{Connection, ObjectKind, SchemaObject};
use ui::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ContextKind {
    Table,
    Results,
    Schema,
}

impl ContextKind {
    pub fn icon(self) -> IconName {
        match self {
            Self::Table => IconName::Table2,
            Self::Results => IconName::Layers,
            Self::Schema => IconName::ListTree,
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
    pub fn add(&mut self, kind: ContextKind, label: SharedString) -> bool {
        if self
            .chips
            .iter()
            .any(|chip| chip.kind == kind && chip.label == label)
        {
            return false;
        }
        self.next += 1;
        self.chips.push(ContextChip {
            id: self.next,
            kind,
            label,
        });
        true
    }

    pub fn remove(&mut self, id: u32) -> Option<ContextChip> {
        let index = self.chips.iter().position(|chip| chip.id == id)?;
        Some(self.chips.remove(index))
    }

    pub fn clear(&mut self) {
        self.chips.clear();
        self.hide_connection = false;
        self.hide_tab = false;
    }
}

pub(crate) fn queryable_objects(connection: &Connection, limit: usize) -> Vec<SharedString> {
    let mut out = Vec::new();
    collect(&connection.objects, &mut out, limit);
    out
}

fn collect(objects: &[SchemaObject], out: &mut Vec<SharedString>, limit: usize) {
    for object in objects {
        if out.len() >= limit {
            return;
        }
        if object.kind.is_queryable() {
            out.push(SharedString::from(object.name.to_string()));
        } else if object.kind != ObjectKind::Column {
            collect(&object.children, out, limit);
        }
    }
}
