use domain::{DriverFamily, DriverKind, ObjectId, ObjectKind, SchemaObject};

type Columns = [(&'static str, &'static str); 4];

const TABLES: [(&str, &str, Columns); 3] = [
    (
        "customers",
        "1.2k",
        [
            ("id", "int8"),
            ("email", "text"),
            ("plan", "text"),
            ("created_at", "timestamptz"),
        ],
    ),
    (
        "invoices",
        "8.4k",
        [
            ("id", "int8"),
            ("customer_id", "int8"),
            ("amount", "numeric"),
            ("issued_at", "timestamptz"),
        ],
    ),
    (
        "audit_log",
        "52k",
        [
            ("id", "int8"),
            ("actor", "text"),
            ("action", "text"),
            ("at", "timestamptz"),
        ],
    ),
];

struct Ids(u32);

impl Ids {
    fn next(&mut self) -> ObjectId {
        self.0 += 1;
        ObjectId(self.0)
    }
}

fn object(
    ids: &mut Ids,
    kind: ObjectKind,
    name: &str,
    detail: Option<&str>,
    children: Vec<SchemaObject>,
) -> SchemaObject {
    SchemaObject {
        id: ids.next(),
        kind,
        name: name.into(),
        detail: detail.map(Into::into),
        children,
    }
}

pub(crate) fn generated_objects(driver: DriverKind, database: &str) -> Vec<SchemaObject> {
    let (group, kind) = match driver.family() {
        DriverFamily::Document => ("Collections", ObjectKind::Collection),
        DriverFamily::KeyValue => ("Keys", ObjectKind::Key),
        _ => ("Tables", ObjectKind::Table),
    };
    let mut ids = Ids(0);
    let tables = TABLES
        .iter()
        .map(|(name, rows, columns)| {
            let columns = if kind == ObjectKind::Key {
                Vec::new()
            } else {
                columns
                    .iter()
                    .enumerate()
                    .map(|(ix, (column, ty))| {
                        let column_kind = if ix == 0 {
                            ObjectKind::PrimaryKey
                        } else {
                            ObjectKind::Column
                        };
                        object(&mut ids, column_kind, column, Some(ty), Vec::new())
                    })
                    .collect()
            };
            object(&mut ids, kind, name, Some(rows), columns)
        })
        .collect::<Vec<_>>();
    let count = tables.len().to_string();
    let group = object(&mut ids, ObjectKind::Group, group, Some(&count), tables);
    vec![object(
        &mut ids,
        ObjectKind::Database,
        database,
        None,
        vec![group],
    )]
}
