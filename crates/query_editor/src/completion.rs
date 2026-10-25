use std::rc::Rc;

use domain::{Connection, ObjectKind, SchemaObject};
use ui::prelude::*;

const MAX_SUGGESTIONS: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CompletionKind {
    Table,
    Column,
}

pub(crate) struct Completion {
    pub kind: CompletionKind,
    pub items: Rc<[SharedString]>,
    pub selected: usize,
}

impl Completion {
    pub fn select_next(&mut self) {
        self.selected = (self.selected + 1) % self.items.len().max(1);
    }

    pub fn select_previous(&mut self) {
        let count = self.items.len().max(1);
        self.selected = (self.selected + count - 1) % count;
    }

    pub fn current(&self) -> Option<SharedString> {
        self.items.get(self.selected).cloned()
    }
}

fn trigger(before_cursor: &str) -> Option<(CompletionKind, Option<&str>)> {
    if let Some(prefix) = before_cursor.strip_suffix('.') {
        let qualifier = prefix
            .rsplit(|c: char| !c.is_alphanumeric() && c != '_')
            .next()
            .filter(|word| !word.is_empty())?;
        return Some((CompletionKind::Column, Some(qualifier)));
    }
    let keyword = before_cursor.strip_suffix(' ')?.trim_end();
    let last = keyword.rsplit(char::is_whitespace).next()?;
    (last.eq_ignore_ascii_case("FROM") || last.eq_ignore_ascii_case("JOIN"))
        .then_some((CompletionKind::Table, None))
}

fn collect_tables(objects: &[SchemaObject], schema: Option<&str>, out: &mut Vec<SharedString>) {
    for object in objects {
        if out.len() >= MAX_SUGGESTIONS {
            return;
        }
        if object.kind.is_queryable() {
            out.push(match schema {
                Some(schema) => SharedString::from(format!("{schema}.{}", object.name)),
                None => SharedString::from(&object.name),
            });
            continue;
        }
        let schema = if object.kind == ObjectKind::Schema {
            Some(object.name.as_ref())
        } else {
            schema
        };
        collect_tables(&object.children, schema, out);
    }
}

fn find_table<'a>(objects: &'a [SchemaObject], name: &str) -> Option<&'a SchemaObject> {
    objects.iter().find_map(|object| {
        if object.kind.is_queryable() && object.name.eq_ignore_ascii_case(name) {
            Some(object)
        } else {
            find_table(&object.children, name)
        }
    })
}

fn first_table(objects: &[SchemaObject]) -> Option<&SchemaObject> {
    objects.iter().find_map(|object| {
        if object.kind.is_queryable() {
            Some(object)
        } else {
            first_table(&object.children)
        }
    })
}

fn collect_columns(table: &SchemaObject, out: &mut Vec<SharedString>) {
    for child in &table.children {
        if out.len() >= MAX_SUGGESTIONS {
            return;
        }
        if child.kind == ObjectKind::Column {
            out.push(SharedString::from(&child.name));
        } else {
            collect_columns(child, out);
        }
    }
}

fn alias_target<'a>(text: &'a str, alias: &str) -> Option<&'a str> {
    let words: Vec<&str> = text.split_whitespace().collect();
    words.windows(3).find_map(|window| {
        let &[table, keyword, name] = window else {
            return None;
        };
        let name = name.trim_end_matches([',', ';', ')']);
        (keyword.eq_ignore_ascii_case("AS") && name.eq_ignore_ascii_case(alias))
            .then(|| table.rsplit('.').next().unwrap_or(table))
    })
}

pub(crate) fn completion_for(
    before_cursor: &str,
    text: &str,
    connection: Option<&Connection>,
) -> Option<Completion> {
    let (kind, qualifier) = trigger(before_cursor)?;
    let objects = connection.map_or(&[][..], |connection| connection.objects.as_slice());
    let mut items = Vec::new();
    match kind {
        CompletionKind::Table => collect_tables(objects, None, &mut items),
        CompletionKind::Column => {
            let qualifier = qualifier.unwrap_or_default();
            let table = find_table(objects, qualifier)
                .or_else(|| {
                    alias_target(text, qualifier).and_then(|name| find_table(objects, name))
                })
                .or_else(|| first_table(objects));
            if let Some(table) = table {
                collect_columns(table, &mut items);
            }
            if items.is_empty() {
                items.extend(["id", "created_at", "updated_at"].map(SharedString::from));
            }
        }
    }
    (!items.is_empty()).then(|| Completion {
        kind,
        items: items.into(),
        selected: 0,
    })
}
