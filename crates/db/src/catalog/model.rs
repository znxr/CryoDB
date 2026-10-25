#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum RelationKind {
    Table,
    View,
    MaterializedView,
}

#[derive(Debug, Default)]
pub(crate) struct RawColumn {
    pub(crate) name: String,
    pub(crate) data_type: String,
    pub(crate) primary: bool,
}

#[derive(Debug)]
pub(crate) struct RawRelation {
    pub(crate) name: String,
    pub(crate) kind: RelationKind,
    pub(crate) rows: Option<u64>,
    pub(crate) columns: Vec<RawColumn>,
}

#[derive(Debug)]
pub(crate) struct RawRoutine {
    pub(crate) name: String,
    pub(crate) signature: String,
}

#[derive(Debug)]
pub(crate) struct RawSequence {
    pub(crate) name: String,
    pub(crate) data_type: String,
}

#[derive(Debug, Default)]
pub(crate) struct RawSchema {
    pub(crate) name: String,
    pub(crate) relations: Vec<RawRelation>,
    pub(crate) routines: Vec<RawRoutine>,
    pub(crate) sequences: Vec<RawSequence>,
}

#[derive(Debug)]
pub(crate) struct RawNode {
    pub(crate) kind: domain::ObjectKind,
    pub(crate) name: String,
    pub(crate) detail: Option<String>,
    pub(crate) children: Vec<RawNode>,
}

impl RawNode {
    pub(crate) fn leaf(
        kind: domain::ObjectKind,
        name: impl Into<String>,
        detail: Option<String>,
    ) -> Self {
        Self {
            kind,
            name: name.into(),
            detail,
            children: Vec::new(),
        }
    }
}

#[derive(Debug)]
pub(crate) enum DatabaseContent {
    Schemas(Vec<RawSchema>),
    Flat(RawSchema),
    Nodes(Vec<RawNode>),
}

#[derive(Debug)]
pub(crate) struct RawDatabase {
    pub(crate) name: String,
    pub(crate) content: Option<DatabaseContent>,
}

impl RawDatabase {
    pub(crate) fn unloaded(name: String) -> Self {
        Self {
            name,
            content: None,
        }
    }
}

impl RawSchema {
    pub(crate) fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }
}
