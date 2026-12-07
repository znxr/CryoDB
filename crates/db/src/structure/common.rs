use std::sync::Arc;

use domain::{
    ColumnDefinition, ConstraintDefinition, ConstraintKind, ForeignKeyDefinition, ForeignKeyRef,
    IndexDefinition, ReferentialAction, TableStats, TriggerTiming,
};

pub(crate) const NOT_APPLICABLE: &str = "n/a";
pub(crate) const NEVER: &str = "never";

pub(crate) fn referential_action(raw: &str) -> ReferentialAction {
    match raw.trim().to_ascii_uppercase().as_str() {
        "R" | "RESTRICT" => ReferentialAction::Restrict,
        "C" | "CASCADE" => ReferentialAction::Cascade,
        "N" | "SET NULL" => ReferentialAction::SetNull,
        "D" | "SET DEFAULT" => ReferentialAction::SetDefault,
        _ => ReferentialAction::NoAction,
    }
}

pub(crate) fn trigger_timing(raw: &str) -> TriggerTiming {
    match raw.trim().to_ascii_uppercase().as_str() {
        "AFTER" => TriggerTiming::After,
        "INSTEAD OF" => TriggerTiming::InsteadOf,
        _ => TriggerTiming::Before,
    }
}

pub(crate) fn names(values: impl IntoIterator<Item = String>) -> Vec<Arc<str>> {
    values.into_iter().map(Arc::from).collect()
}

pub(crate) fn unique_constraint(name: &str, columns: &[Arc<str>]) -> ConstraintDefinition {
    ConstraintDefinition {
        name: name.into(),
        kind: ConstraintKind::Unique,
        definition: format!("UNIQUE ({})", columns.join(", ")).into(),
    }
}

pub(crate) fn link_keys(
    columns: &mut [ColumnDefinition],
    indexes: &[IndexDefinition],
    foreign_keys: &[ForeignKeyDefinition],
    local_schema: &str,
) {
    for column in columns.iter_mut() {
        let single =
            |index: &IndexDefinition| index.columns.len() == 1 && index.columns[0] == column.name;
        if indexes
            .iter()
            .any(|index| index.primary && index.columns.contains(&column.name))
        {
            column.primary_key = true;
        }
        column.unique |= indexes
            .iter()
            .any(|index| (index.unique || index.primary) && single(index));
        column.foreign_key = foreign_keys
            .iter()
            .find(|key| key.columns.len() == 1 && key.columns[0] == column.name)
            .and_then(|key| {
                let table = key
                    .references_table
                    .strip_prefix(local_schema)
                    .and_then(|rest| rest.strip_prefix('.'))
                    .unwrap_or(&key.references_table);
                Some(ForeignKeyRef {
                    table: table.into(),
                    column: key.references_columns.first()?.clone(),
                })
            });
    }
}

pub(crate) fn empty_stats(rows: u64, vacuum: &str) -> TableStats {
    TableStats {
        rows_estimate: rows,
        total_size: NOT_APPLICABLE.into(),
        table_size: NOT_APPLICABLE.into(),
        index_size: NOT_APPLICABLE.into(),
        toast_size: NOT_APPLICABLE.into(),
        seq_scans: 0,
        index_scans: 0,
        live_tuples: rows,
        dead_tuples: 0,
        last_vacuum: vacuum.into(),
        last_analyze: vacuum.into(),
    }
}

pub(crate) fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(name: &str) -> ColumnDefinition {
        ColumnDefinition {
            position: 1,
            name: name.into(),
            data_type: "int8".into(),
            nullable: true,
            default: None,
            primary_key: false,
            unique: false,
            foreign_key: None,
            comment: None,
        }
    }

    fn index(name: &str, columns: &[&str], unique: bool, primary: bool) -> IndexDefinition {
        IndexDefinition {
            name: name.into(),
            columns: columns.iter().map(|c| Arc::from(*c)).collect(),
            unique,
            primary,
            method: "btree".into(),
            size: NOT_APPLICABLE.into(),
            scans: 0,
        }
    }

    #[test]
    fn keys_flow_into_column_flags() {
        let mut columns = vec![
            column("id"),
            column("user_id"),
            column("email"),
            column("a"),
        ];
        let indexes = vec![
            index("t_pkey", &["id"], true, true),
            index("t_email_key", &["email"], true, false),
            index("t_a_b", &["a", "b"], true, false),
        ];
        let foreign_keys = vec![ForeignKeyDefinition {
            name: "t_user_id_fkey".into(),
            columns: vec!["user_id".into()],
            references_table: "public.users".into(),
            references_columns: vec!["id".into()],
            on_delete: ReferentialAction::Cascade,
            on_update: ReferentialAction::NoAction,
        }];
        link_keys(&mut columns, &indexes, &foreign_keys, "public");
        assert!(columns[0].primary_key && columns[0].unique);
        assert_eq!(
            columns[1].foreign_key,
            Some(ForeignKeyRef {
                table: "users".into(),
                column: "id".into()
            })
        );
        assert!(columns[2].unique && !columns[2].primary_key);
        assert!(!columns[3].unique);
    }

    #[test]
    fn referential_actions_accept_codes_and_words() {
        assert_eq!(referential_action("c"), ReferentialAction::Cascade);
        assert_eq!(referential_action("SET NULL"), ReferentialAction::SetNull);
        assert_eq!(referential_action("a"), ReferentialAction::NoAction);
        assert_eq!(trigger_timing("instead of"), TriggerTiming::InsteadOf);
    }
}
