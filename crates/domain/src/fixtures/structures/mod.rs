mod build;
mod ddl;
mod dialect;
mod generic;
mod orders;
mod users;

use crate::{ConnectionId, TableStructure};

pub fn structure_for(connection: ConnectionId, name: &str) -> TableStructure {
    let table = name.rsplit('.').next().unwrap_or(name);
    match (connection, table) {
        (ConnectionId(1), "users") => users::structure(),
        (ConnectionId(1), "orders") => orders::structure(),
        _ => generic::structure(connection, table),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ObjectKind, TableKind, fixtures};

    #[test]
    fn hand_written_tables_match_their_datasets() {
        for (name, dataset) in [("users", fixtures::users()), ("orders", fixtures::orders())] {
            let structure = structure_for(ConnectionId(1), name);
            let expected: Vec<&str> = dataset
                .columns()
                .iter()
                .map(|column| &*column.name)
                .collect();
            let actual: Vec<&str> = structure
                .columns
                .iter()
                .map(|column| &*column.name)
                .collect();
            assert_eq!(actual, expected);
            assert!(
                structure
                    .ddl
                    .starts_with(&format!("CREATE TABLE public.{name} ("))
            );
        }
    }

    #[test]
    fn qualified_names_resolve_to_the_same_table() {
        assert_eq!(
            structure_for(ConnectionId(1), "public.orders"),
            structure_for(ConnectionId(1), "orders")
        );
    }

    #[test]
    fn fallback_mirrors_catalog_columns_and_infers_references() {
        let structure = structure_for(ConnectionId(1), "order_items");
        assert_eq!(&*structure.schema, "public");
        assert_eq!(structure.columns.len(), 5);
        assert!(structure.columns[0].primary_key);
        let references: Vec<&str> = structure
            .foreign_keys
            .iter()
            .map(|foreign_key| &*foreign_key.references_table)
            .collect();
        assert_eq!(references, ["public.orders", "public.products"]);
        assert_eq!(structure.stats.rows_estimate, 612_000);
        assert!(
            structure
                .ddl
                .contains("CONSTRAINT order_items_pkey PRIMARY KEY (id)")
        );
    }

    #[test]
    fn fallback_covers_every_queryable_catalog_object() {
        for connection in fixtures::connections() {
            let mut stack: Vec<_> = connection.objects.iter().collect();
            while let Some(object) = stack.pop() {
                stack.extend(object.children.iter());
                if !object.kind.is_queryable() {
                    continue;
                }
                let structure = structure_for(connection.id, &object.name);
                assert_eq!(structure.name, object.name);
                assert!(!structure.ddl.is_empty());
                if object.kind == ObjectKind::View {
                    assert_eq!(structure.kind, TableKind::View);
                }
            }
        }
    }

    #[test]
    fn unknown_tables_produce_an_empty_structure() {
        let structure = structure_for(ConnectionId(8), "SalesOrderHeader");
        assert!(structure.columns.is_empty());
        assert_eq!(structure.stats.rows_estimate, 0);
    }
}
