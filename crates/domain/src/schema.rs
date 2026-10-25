use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ObjectId(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ObjectKind {
    Database,
    Schema,
    Group,
    Table,
    View,
    MaterializedView,
    Function,
    Sequence,
    Index,
    Column,
    PrimaryKey,
    Collection,
    Key,
}

impl ObjectKind {
    pub const fn is_queryable(self) -> bool {
        matches!(
            self,
            Self::Table | Self::View | Self::MaterializedView | Self::Collection | Self::Key
        )
    }
}

#[derive(Clone, Debug)]
pub struct SchemaObject {
    pub id: ObjectId,
    pub kind: ObjectKind,
    pub name: Arc<str>,
    pub detail: Option<Arc<str>>,
    pub children: Vec<SchemaObject>,
}

impl SchemaObject {
    pub fn has_children(&self) -> bool {
        !self.children.is_empty()
    }
}
