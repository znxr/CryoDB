use std::sync::Arc;

use domain::{ConnectionId, DriverKind, QueryLanguage};

use crate::{
    session::Session,
    sql_text::{
        PREVIEW_ROWS, find_column_type, key_kind, outline_into, read_key, relation_container,
        select_rows,
    },
    transfer::collect_tables,
};

impl Session {
    pub fn relation_schema(&self, id: ConnectionId, name: &str) -> Option<String> {
        let connection = self.connection(id)?;
        relation_container(&connection.objects, name, connection.database.as_deref())
            .map(|container| container.to_string())
            .or_else(|| {
                matches!(connection.driver, DriverKind::MySql | DriverKind::MariaDb)
                    .then(|| connection.database.as_deref().map(str::to_string))
                    .flatten()
            })
            .filter(|schema| !schema.is_empty())
    }

    pub fn select_rows_sql(&self, id: ConnectionId, name: &str) -> String {
        let Some(connection) = self.connection(id) else {
            return select_rows(DriverKind::Postgres, "", name, PREVIEW_ROWS);
        };
        let driver = connection.driver;
        if driver == DriverKind::Redis
            && let Some(kind) = key_kind(&connection.objects, name)
        {
            return read_key(name, kind, PREVIEW_ROWS);
        }
        if driver.info().language != QueryLanguage::Sql {
            return select_rows(driver, "", name, PREVIEW_ROWS);
        }
        let container =
            relation_container(&connection.objects, name, connection.database.as_deref());
        match container {
            Some(container) => select_rows(driver, &container, name, PREVIEW_ROWS),
            None => {
                let (schema, table) = name.rsplit_once('.').unwrap_or(("", name));
                select_rows(driver, schema, table, PREVIEW_ROWS)
            }
        }
    }
}

impl Session {
    pub fn catalog_column_type(&self, id: ConnectionId, column: &str) -> Option<Arc<str>> {
        let connection = self.connection(id)?;
        find_column_type(&connection.objects, column)
    }
}

impl Session {
    pub fn catalog_outline(&self, id: ConnectionId, limit: usize) -> String {
        let Some(connection) = self.connection(id) else {
            return String::new();
        };
        let mut out = String::new();
        outline_into(&connection.objects, "", &mut out, limit);
        if out.len() > limit {
            let mut cut = limit;
            while !out.is_char_boundary(cut) {
                cut -= 1;
            }
            out.truncate(cut);
        }
        out
    }
}

impl Session {
    pub fn catalog_tables(&self, id: domain::ConnectionId) -> Vec<(String, String)> {
        let Some(connection) = self.connection(id) else {
            return Vec::new();
        };
        let mut tables = Vec::new();
        collect_tables(
            &connection.objects,
            None,
            connection.database.as_deref(),
            &mut tables,
        );
        if tables.is_empty() {
            collect_tables(&connection.objects, None, None, &mut tables);
        }
        tables
    }
}
