use std::collections::HashSet;
use ui::t;

use domain::{
    Connection, ConnectionId, ConnectionStatus, DriverKind, Environment, ObjectId, ObjectKind,
    SchemaObject,
};
use gpui::SharedString;

const SYSTEM_ID_BASE: u32 = 0x4000_0000;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum NodeKey {
    Connection(ConnectionId),
    Object(ConnectionId, ObjectId),
    Others,
}

impl NodeKey {
    pub fn connection(self) -> Option<ConnectionId> {
        match self {
            Self::Connection(id) | Self::Object(id, _) => Some(id),
            Self::Others => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(crate) enum SortMode {
    #[default]
    Catalog,
    Name,
    Type,
}

impl SortMode {
    pub const ALL: [Self; 3] = [Self::Catalog, Self::Name, Self::Type];

    pub fn label(self) -> &'static str {
        match self {
            Self::Catalog => t("Catalog order"),
            Self::Name => t("Name"),
            Self::Type => t("Type"),
        }
    }
}

pub(crate) struct TreeOptions {
    pub query: String,
    pub collapsed: HashSet<NodeKey>,
    pub show_system: bool,
    pub show_counts: bool,
    pub sort: SortMode,
}

impl Default for TreeOptions {
    fn default() -> Self {
        Self {
            query: String::new(),
            collapsed: HashSet::new(),
            show_system: false,
            show_counts: true,
            sort: SortMode::Catalog,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum RowKind {
    Connection {
        driver: DriverKind,
        environment: Environment,
        status: ConnectionStatus,
    },
    Object(ObjectKind),
    Others,
}

#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub key: NodeKey,
    pub depth: usize,
    pub label: SharedString,
    pub detail: Option<SharedString>,
    pub kind: RowKind,
    pub expandable: bool,
    pub expanded: bool,
    pub parent: Option<SharedString>,
    pub system: bool,
}

pub(crate) fn system_schemas(driver: DriverKind) -> &'static [&'static str] {
    match driver {
        DriverKind::Postgres | DriverKind::CockroachDb => &["pg_catalog", "information_schema"],
        DriverKind::MySql | DriverKind::MariaDb => {
            &["information_schema", "performance_schema", "sys"]
        }
        DriverKind::SqlServer => &["sys", "INFORMATION_SCHEMA"],
        DriverKind::Oracle => &["SYS", "SYSTEM"],
        DriverKind::ClickHouse => &["system", "INFORMATION_SCHEMA"],
        _ => &[],
    }
}

fn kind_rank(kind: ObjectKind) -> u8 {
    match kind {
        ObjectKind::Database => 0,
        ObjectKind::Schema => 1,
        ObjectKind::Group => 2,
        ObjectKind::Table => 3,
        ObjectKind::View => 4,
        ObjectKind::MaterializedView => 5,
        ObjectKind::Collection => 6,
        ObjectKind::Key => 7,
        ObjectKind::Function => 8,
        ObjectKind::Sequence => 9,
        ObjectKind::Index => 10,
        ObjectKind::PrimaryKey => 11,
        ObjectKind::Column => 12,
    }
}

fn cmp_name(a: &str, b: &str) -> std::cmp::Ordering {
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
}

fn ordered(objects: &[SchemaObject], sort: SortMode, keep: bool) -> Vec<&SchemaObject> {
    let mut list: Vec<&SchemaObject> = objects.iter().collect();
    if keep {
        return list;
    }
    match sort {
        SortMode::Catalog => {}
        SortMode::Name => list.sort_by(|a, b| cmp_name(&a.name, &b.name)),
        SortMode::Type => list.sort_by(|a, b| {
            kind_rank(a.kind)
                .cmp(&kind_rank(b.kind))
                .then_with(|| cmp_name(&a.name, &b.name))
        }),
    }
    list
}

fn switches_database(driver: DriverKind) -> bool {
    matches!(
        driver,
        DriverKind::MySql | DriverKind::MariaDb | DriverKind::Postgres | DriverKind::CockroachDb
    )
}

struct Walker<'a> {
    expanded: &'a HashSet<NodeKey>,
    options: &'a TreeOptions,
    rows: &'a mut Vec<Row>,
    connection: ConnectionId,
    driver: DriverKind,
}

impl Walker<'_> {
    fn matches(&self, name: &str) -> bool {
        name.to_lowercase().contains(&self.options.query)
    }

    fn has_system(&self, object: &SchemaObject) -> bool {
        object.kind == ObjectKind::Database
            && self.options.show_system
            && !system_schemas(self.driver).is_empty()
    }

    fn any_match(&self, objects: &[SchemaObject]) -> bool {
        objects
            .iter()
            .any(|object| self.matches(&object.name) || self.subtree_matches(object))
    }

    fn subtree_matches(&self, object: &SchemaObject) -> bool {
        self.any_match(&object.children)
            || (self.has_system(object)
                && system_schemas(self.driver)
                    .iter()
                    .any(|name| self.matches(name)))
    }

    fn objects(
        &mut self,
        objects: &[SchemaObject],
        depth: usize,
        parent: Option<&SharedString>,
        filtering: bool,
    ) {
        for object in ordered(objects, self.options.sort, parent.is_some()) {
            let self_match = !filtering || self.matches(&object.name);
            let child_match = filtering && self.subtree_matches(object);
            if !self_match && !child_match {
                continue;
            }
            let key = NodeKey::Object(self.connection, object.id);
            let expanded = (child_match && !self.options.collapsed.contains(&key))
                || self.expanded.contains(&key);
            let label = SharedString::from(&object.name);
            let hide_detail = !self.options.show_counts
                && matches!(
                    object.kind,
                    ObjectKind::Table
                        | ObjectKind::View
                        | ObjectKind::MaterializedView
                        | ObjectKind::Collection
                        | ObjectKind::Group
                );
            self.rows.push(Row {
                key,
                depth,
                label: label.clone(),
                detail: object
                    .detail
                    .as_ref()
                    .filter(|_| !hide_detail)
                    .map(SharedString::from),
                kind: RowKind::Object(object.kind),
                expandable: object.has_children()
                    || self.has_system(object)
                    || (object.kind == ObjectKind::Database && switches_database(self.driver)),
                expanded,
                parent: parent.cloned(),
                system: false,
            });
            if expanded {
                let next_parent = if object.kind.is_queryable() {
                    Some(&label)
                } else {
                    parent
                };
                self.objects(&object.children, depth + 1, next_parent, child_match);
                if self.has_system(object) {
                    self.system(object.id, depth + 1, child_match);
                }
            }
        }
    }

    fn system(&mut self, database: ObjectId, depth: usize, filtering: bool) {
        for (ix, name) in system_schemas(self.driver).iter().enumerate() {
            if filtering && !self.matches(name) {
                continue;
            }
            let id = ObjectId(SYSTEM_ID_BASE + database.0 * 16 + ix as u32);
            self.rows.push(Row {
                key: NodeKey::Object(self.connection, id),
                depth,
                label: SharedString::from(*name),
                detail: Some(SharedString::from("system")),
                kind: RowKind::Object(ObjectKind::Schema),
                expandable: false,
                expanded: false,
                parent: None,
                system: true,
            });
        }
    }
}

pub(crate) fn flatten(
    connections: &[Connection],
    expanded: &HashSet<NodeKey>,
    options: &TreeOptions,
) -> Vec<Row> {
    let mut list: Vec<&Connection> = connections.iter().collect();
    match options.sort {
        SortMode::Catalog => {}
        SortMode::Name => list.sort_by(|a, b| cmp_name(&a.name, &b.name)),
        SortMode::Type => list.sort_by(|a, b| {
            cmp_name(a.driver.name(), b.driver.name()).then_with(|| cmp_name(&a.name, &b.name))
        }),
    }

    let open = |connection: &Connection| {
        matches!(
            connection.status,
            ConnectionStatus::Connected | ConnectionStatus::Connecting
        )
    };
    let split = list.iter().any(|connection| open(connection))
        && list.iter().any(|connection| !open(connection));
    if split {
        list.sort_by_key(|connection| !open(connection));
    }
    let filtering = !options.query.is_empty();
    let mut rows = Vec::with_capacity(connections.len() * 8);
    let mut header: Option<usize> = None;
    let mut hidden = 0usize;
    for connection in list {
        let other = split && !open(connection);
        if other && header.is_none() {
            header = Some(rows.len());
            rows.push(Row {
                key: NodeKey::Others,
                depth: 0,
                label: SharedString::from(t("Other connections")),
                detail: None,
                kind: RowKind::Others,
                expandable: true,
                expanded: expanded.contains(&NodeKey::Others),
                parent: None,
                system: false,
            });
        }
        let base = usize::from(other);
        let mut walker = Walker {
            expanded,
            options,
            rows: &mut rows,
            connection: connection.id,
            driver: connection.driver,
        };
        let self_match = !filtering || walker.matches(&connection.name);
        let child_match = filtering && walker.any_match(&connection.objects);
        if !self_match && !child_match {
            continue;
        }
        if other {
            hidden += 1;
            if !filtering && !expanded.contains(&NodeKey::Others) {
                continue;
            }
        }
        let key = NodeKey::Connection(connection.id);
        let is_expanded =
            (child_match && !options.collapsed.contains(&key)) || expanded.contains(&key);
        walker.rows.push(Row {
            key,
            depth: base,
            label: SharedString::from(&connection.name),
            detail: None,
            kind: RowKind::Connection {
                driver: connection.driver,
                environment: connection.environment,
                status: connection.status,
            },
            expandable: !connection.objects.is_empty(),
            expanded: is_expanded,
            parent: None,
            system: false,
        });
        if is_expanded {
            walker.objects(&connection.objects, base + 1, None, child_match);
        }
    }
    if let Some(index) = header {
        if hidden == 0 {
            rows.remove(index);
        } else {
            rows[index].detail = Some(SharedString::from(hidden.to_string()));
            if filtering && !options.collapsed.contains(&NodeKey::Others) {
                rows[index].expanded = true;
            }
        }
    }
    rows
}

pub(crate) fn find_object(
    connections: &[Connection],
    connection: ConnectionId,
    id: ObjectId,
) -> Option<&SchemaObject> {
    let connection = connections.iter().find(|c| c.id == connection)?;
    find_in(&connection.objects, id)
}

fn find_in(objects: &[SchemaObject], id: ObjectId) -> Option<&SchemaObject> {
    objects.iter().find_map(|object| {
        if object.id == id {
            Some(object)
        } else {
            find_in(&object.children, id)
        }
    })
}

pub(crate) fn expand_into(connection: &Connection, expanded: &mut HashSet<NodeKey>) {
    expanded.insert(NodeKey::Connection(connection.id));
    let current = connection.database.as_deref();
    let mut level = connection
        .objects
        .iter()
        .find(|object| object.kind == ObjectKind::Database && Some(&*object.name) == current)
        .or_else(|| connection.objects.first());
    while let Some(object) = level {
        if matches!(object.kind, ObjectKind::Table | ObjectKind::Key) {
            break;
        }
        expanded.insert(NodeKey::Object(connection.id, object.id));
        level = object.children.first();
    }
}

pub(crate) fn default_expanded(connections: &[Connection]) -> HashSet<NodeKey> {
    let mut expanded = HashSet::new();
    if let Some(first) = connections.first() {
        expand_into(first, &mut expanded);
    }
    expanded
}

#[cfg(test)]
mod tests {
    use domain::ConnectionProfile;

    use super::*;

    fn connection(id: u32, name: &str, status: ConnectionStatus) -> Connection {
        let mut connection = Connection::from_profile(
            ConnectionId(id),
            ConnectionProfile::new(name, DriverKind::Postgres),
        );
        connection.name = name.into();
        connection.status = status;
        connection
    }

    fn labels(rows: &[Row]) -> Vec<(usize, String)> {
        rows.iter()
            .map(|row| (row.depth, row.label.to_string()))
            .collect()
    }

    #[test]
    fn open_connections_come_first_and_the_rest_fold_away() {
        let idle = ConnectionStatus::Disconnected;
        let all = [
            connection(1, "prod", idle),
            connection(2, "local", ConnectionStatus::Connected),
            connection(3, "logs", idle),
        ];
        let mut expanded = HashSet::new();
        let options = TreeOptions::default();
        let rows = flatten(&all, &expanded, &options);
        assert_eq!(
            labels(&rows),
            [(0, "local".into()), (0, "Other connections".into())]
        );
        assert_eq!(
            rows[1].detail.as_ref().map(ToString::to_string),
            Some("2".to_string())
        );
        assert!(!rows[1].expanded);

        expanded.insert(NodeKey::Others);
        let rows = flatten(&all, &expanded, &options);
        assert_eq!(
            labels(&rows),
            [
                (0, "local".into()),
                (0, "Other connections".into()),
                (1, "prod".into()),
                (1, "logs".into())
            ]
        );

        let filter = TreeOptions {
            query: String::from("log"),
            ..TreeOptions::default()
        };
        let rows = flatten(&all, &HashSet::new(), &filter);
        assert_eq!(
            labels(&rows),
            [(0, "Other connections".into()), (1, "logs".into())]
        );
        assert!(rows[0].expanded);

        let none_open = [connection(1, "prod", idle), connection(3, "logs", idle)];
        let rows = flatten(&none_open, &HashSet::new(), &options);
        assert_eq!(labels(&rows), [(0, "prod".into()), (0, "logs".into())]);
    }

    #[test]
    fn filtered_nodes_can_be_collapsed() {
        let object = |id, kind, name: &str, children| SchemaObject {
            id: ObjectId(id),
            kind,
            name: name.into(),
            detail: None,
            children,
        };
        let mut local = connection(1, "local", ConnectionStatus::Connected);
        local.objects = vec![object(
            1,
            ObjectKind::Table,
            "users",
            vec![object(2, ObjectKind::Column, "user_id", Vec::new())],
        )];
        let mut filter = TreeOptions {
            query: String::from("user"),
            ..TreeOptions::default()
        };
        let all = [local];
        assert_eq!(flatten(&all, &HashSet::new(), &filter).len(), 3);
        filter
            .collapsed
            .insert(NodeKey::Object(ConnectionId(1), ObjectId(1)));
        let rows = flatten(&all, &HashSet::new(), &filter);
        assert_eq!(labels(&rows), [(0, "local".into()), (1, "users".into())]);
        assert!(!rows[1].expanded);
    }
}
