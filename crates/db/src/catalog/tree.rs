use domain::{ObjectKind, SchemaObject};

use super::{
    ids::{IdTable, SEPARATOR},
    model::{
        DatabaseContent, RawColumn, RawDatabase, RawNode, RawRelation, RawSchema, RelationKind,
    },
};
use crate::format::compact_count;

pub const GROUP_TABLES: &str = "Tables";
pub const GROUP_VIEWS: &str = "Views";
pub const GROUP_FUNCTIONS: &str = "Functions";
pub const GROUP_SEQUENCES: &str = "Sequences";

struct Builder<'a> {
    ids: &'a mut IdTable,
    path: String,
}

impl Builder<'_> {
    fn enter(&mut self, name: &str) -> usize {
        let mark = self.path.len();
        if !self.path.is_empty() {
            self.path.push(SEPARATOR);
        }
        self.path.push_str(name);
        mark
    }

    fn leave(&mut self, mark: usize) {
        self.path.truncate(mark);
    }

    fn node(
        &mut self,
        kind: ObjectKind,
        name: &str,
        detail: Option<String>,
        children: impl FnOnce(&mut Self) -> Vec<SchemaObject>,
    ) -> SchemaObject {
        let mark = self.enter(name);
        let id = self.ids.id(&self.path);
        let children = children(self);
        self.leave(mark);
        SchemaObject {
            id,
            kind,
            name: name.into(),
            detail: detail.map(Into::into),
            children,
        }
    }

    fn database(&mut self, database: RawDatabase) -> SchemaObject {
        self.node(
            ObjectKind::Database,
            &database.name,
            None,
            |builder| match database.content {
                None => Vec::new(),
                Some(DatabaseContent::Flat(schema)) => builder.groups(schema),
                Some(DatabaseContent::Schemas(schemas)) => schemas
                    .into_iter()
                    .map(|schema| builder.schema(schema))
                    .collect(),
                Some(DatabaseContent::Nodes(nodes)) => nodes
                    .into_iter()
                    .map(|node| builder.raw_node(node))
                    .collect(),
            },
        )
    }

    fn raw_node(&mut self, node: RawNode) -> SchemaObject {
        let children = node.children;
        self.node(node.kind, &node.name, node.detail, |builder| {
            children
                .into_iter()
                .map(|child| builder.raw_node(child))
                .collect()
        })
    }

    fn schema(&mut self, mut schema: RawSchema) -> SchemaObject {
        let name = std::mem::take(&mut schema.name);
        self.node(ObjectKind::Schema, &name, None, |builder| {
            builder.groups(schema)
        })
    }

    fn group(
        &mut self,
        label: &str,
        build: impl FnOnce(&mut Self) -> Vec<SchemaObject>,
    ) -> Option<SchemaObject> {
        let mark = self.enter(label);
        let children = build(self);
        let id = self.ids.id(&self.path);
        self.leave(mark);
        (!children.is_empty()).then(|| SchemaObject {
            id,
            kind: ObjectKind::Group,
            name: label.into(),
            detail: Some(children.len().to_string().into()),
            children,
        })
    }

    fn groups(&mut self, schema: RawSchema) -> Vec<SchemaObject> {
        let (tables, views): (Vec<_>, Vec<_>) = schema
            .relations
            .into_iter()
            .partition(|relation| relation.kind == RelationKind::Table);
        let tables = self.group(GROUP_TABLES, |builder| {
            tables
                .into_iter()
                .map(|table| builder.relation(table))
                .collect()
        });
        let views = self.group(GROUP_VIEWS, |builder| {
            views
                .into_iter()
                .map(|view| builder.relation(view))
                .collect()
        });
        let functions = self.group(GROUP_FUNCTIONS, |builder| {
            schema
                .routines
                .into_iter()
                .map(|routine| {
                    let detail = Some(format!("({})", routine.signature));
                    let key = format!("{}{}", routine.name, detail.as_deref().unwrap_or_default());
                    let mark = builder.enter(&key);
                    let id = builder.ids.id(&builder.path);
                    builder.leave(mark);
                    SchemaObject {
                        id,
                        kind: ObjectKind::Function,
                        name: routine.name.into(),
                        detail: detail.map(Into::into),
                        children: Vec::new(),
                    }
                })
                .collect()
        });
        let sequences = self.group(GROUP_SEQUENCES, |builder| {
            schema
                .sequences
                .into_iter()
                .map(|sequence| {
                    builder.node(
                        ObjectKind::Sequence,
                        &sequence.name,
                        Some(sequence.data_type),
                        |_| Vec::new(),
                    )
                })
                .collect()
        });
        [tables, views, functions, sequences]
            .into_iter()
            .flatten()
            .collect()
    }

    fn relation(&mut self, relation: RawRelation) -> SchemaObject {
        let (kind, detail) = match relation.kind {
            RelationKind::Table => (ObjectKind::Table, relation.rows.map(compact_count)),
            RelationKind::View => (ObjectKind::View, None),
            RelationKind::MaterializedView => (
                ObjectKind::MaterializedView,
                relation.rows.map(compact_count),
            ),
        };
        let columns = relation.columns;
        self.node(kind, &relation.name, detail, |builder| {
            columns
                .into_iter()
                .map(|column| builder.column(column))
                .collect()
        })
    }

    fn column(&mut self, column: RawColumn) -> SchemaObject {
        let kind = if column.primary {
            ObjectKind::PrimaryKey
        } else {
            ObjectKind::Column
        };
        self.node(kind, &column.name, Some(column.data_type), |_| Vec::new())
    }
}

pub(crate) fn build(ids: &mut IdTable, databases: Vec<RawDatabase>) -> Vec<SchemaObject> {
    let mut builder = Builder {
        ids,
        path: String::new(),
    };
    databases
        .into_iter()
        .map(|database| builder.database(database))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{
        ids::IdAllocator,
        model::{RawRoutine, RawSequence},
    };

    fn sample() -> Vec<RawDatabase> {
        let mut public = RawSchema::named("public");
        public.relations.push(RawRelation {
            name: String::from("users"),
            kind: RelationKind::Table,
            rows: Some(12_400),
            columns: vec![
                RawColumn {
                    name: String::from("id"),
                    data_type: String::from("int8"),
                    primary: true,
                },
                RawColumn {
                    name: String::from("email"),
                    data_type: String::from("text"),
                    primary: false,
                },
            ],
        });
        public.relations.push(RawRelation {
            name: String::from("daily"),
            kind: RelationKind::MaterializedView,
            rows: None,
            columns: Vec::new(),
        });
        public.routines.push(RawRoutine {
            name: String::from("calculate_mrr"),
            signature: String::from("uuid"),
        });
        public.sequences.push(RawSequence {
            name: String::from("users_id_seq"),
            data_type: String::from("bigint"),
        });
        vec![
            RawDatabase {
                name: String::from("core"),
                content: Some(DatabaseContent::Schemas(vec![public])),
            },
            RawDatabase::unloaded(String::from("postgres")),
        ]
    }

    #[test]
    fn builds_the_explorer_shape() {
        let allocator = IdAllocator::default();
        let tree = build(&mut allocator.lock(), sample());
        assert_eq!(tree.len(), 2);
        let core = &tree[0];
        assert_eq!(core.kind, ObjectKind::Database);
        let public = &core.children[0];
        assert_eq!(public.kind, ObjectKind::Schema);
        let groups: Vec<&str> = public.children.iter().map(|group| &*group.name).collect();
        assert_eq!(
            groups,
            [GROUP_TABLES, GROUP_VIEWS, GROUP_FUNCTIONS, GROUP_SEQUENCES]
        );
        let tables = &public.children[0];
        assert_eq!(tables.detail.as_deref(), Some("1"));
        let users = &tables.children[0];
        assert_eq!(users.detail.as_deref(), Some("12.4k"));
        assert_eq!(users.children[0].kind, ObjectKind::PrimaryKey);
        assert_eq!(users.children[1].detail.as_deref(), Some("text"));
        assert_eq!(
            public.children[1].children[0].kind,
            ObjectKind::MaterializedView
        );
        assert_eq!(
            public.children[2].children[0].detail.as_deref(),
            Some("(uuid)")
        );
        assert!(tree[1].children.is_empty());
    }

    #[test]
    fn ids_survive_a_refresh_and_never_repeat() {
        let allocator = IdAllocator::default();
        let first = build(&mut allocator.lock(), sample());
        let second = build(&mut allocator.lock(), sample());
        fn collect(objects: &[SchemaObject], ids: &mut Vec<u32>) {
            for object in objects {
                ids.push(object.id.0);
                collect(&object.children, ids);
            }
        }
        let (mut a, mut b) = (Vec::new(), Vec::new());
        collect(&first, &mut a);
        collect(&second, &mut b);
        assert_eq!(a, b);
        let mut unique = a.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), a.len());
        assert!(a.iter().all(|id| *id > 0 && *id < 0x0400_0000));
    }

    #[test]
    fn empty_groups_are_omitted() {
        let allocator = IdAllocator::default();
        let tree = build(
            &mut allocator.lock(),
            vec![RawDatabase {
                name: String::from("main"),
                content: Some(DatabaseContent::Flat(RawSchema::named("main"))),
            }],
        );
        assert!(tree[0].children.is_empty());
    }
}
