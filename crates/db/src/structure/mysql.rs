use std::{collections::BTreeMap, sync::Arc};

use domain::{
    ColumnDefinition, ConnectionId, ConstraintDefinition, ConstraintKind, ForeignKeyDefinition,
    IndexDefinition, TableKind, TableStructure, TriggerDefinition,
};
use sqlx::MySqlPool;

use super::common::{
    NOT_APPLICABLE, collapse_whitespace, empty_stats, link_keys, names, referential_action,
    trigger_timing, unique_constraint,
};
use crate::{
    error::DbError,
    format::pretty_size,
    meta::{my_number, my_opt_text, my_text},
    params::Backend,
    sql::quote,
};

pub(crate) fn column_default(raw: Option<String>, extra: &str) -> Option<String> {
    let value = raw.filter(|value| !value.eq_ignore_ascii_case("NULL"));
    if value.is_none() && extra.to_ascii_lowercase().contains("auto_increment") {
        return Some(String::from("AUTO_INCREMENT"));
    }
    value
}

struct IndexAccumulator {
    unique: bool,
    method: String,
    columns: Vec<String>,
}

async fn index_sizes(pool: &MySqlPool, database: &str, table: &str) -> BTreeMap<String, u64> {
    sqlx::query(
        "SELECT index_name, stat_value * @@innodb_page_size FROM mysql.innodb_index_stats \
         WHERE database_name = ? AND table_name = ? AND stat_name = 'size'",
    )
    .bind(database)
    .bind(table)
    .fetch_all(pool)
    .await
    .unwrap_or_default()
    .iter()
    .filter_map(|row| {
        let size = my_number::<u64>(row, 1)
            .or_else(|| my_number::<i64>(row, 1).and_then(|v| u64::try_from(v).ok()))
            .or_else(|| my_opt_text(row, 1).and_then(|v| v.split('.').next()?.parse().ok()))?;
        Some((my_text(row, 0), size))
    })
    .collect()
}

pub(crate) async fn load(
    pool: &MySqlPool,
    database: &str,
    table: &str,
) -> Result<TableStructure, DbError> {
    let info = sqlx::query(
        "SELECT table_type, engine, table_rows, data_length, index_length, table_comment \
         FROM information_schema.tables WHERE table_schema = ? AND table_name = ?",
    )
    .bind(database)
    .bind(table)
    .fetch_optional(pool)
    .await
    .map_err(DbError::metadata)?
    .ok_or_else(|| DbError::NotFound(format!("Table {database}.{table}")))?;
    let kind = if my_text(&info, 0).to_ascii_uppercase().contains("VIEW") {
        TableKind::View
    } else {
        TableKind::Table
    };
    let rows = my_number::<u64>(&info, 2).unwrap_or(0);
    let data = my_number::<u64>(&info, 3);
    let index_bytes = my_number::<u64>(&info, 4);
    let comment = my_opt_text(&info, 5).filter(|c| !c.is_empty() && kind == TableKind::Table);

    let column_rows = sqlx::query(
        "SELECT ordinal_position, column_name, column_type, is_nullable, column_default, extra, column_comment \
         FROM information_schema.columns WHERE table_schema = ? AND table_name = ? ORDER BY ordinal_position",
    )
    .bind(database)
    .bind(table)
    .fetch_all(pool)
    .await
    .map_err(DbError::metadata)?;
    let mut columns: Vec<ColumnDefinition> = column_rows
        .iter()
        .map(|row| {
            let extra = my_text(row, 5);
            ColumnDefinition {
                position: my_number::<u64>(row, 0)
                    .and_then(|p| u16::try_from(p).ok())
                    .unwrap_or_default(),
                name: my_text(row, 1).into(),
                data_type: my_text(row, 2).into(),
                nullable: my_text(row, 3).eq_ignore_ascii_case("YES"),
                default: column_default(my_opt_text(row, 4), &extra).map(Into::into),
                primary_key: false,
                unique: false,
                foreign_key: None,
                comment: my_opt_text(row, 6)
                    .filter(|c| !c.is_empty())
                    .map(Into::into),
            }
        })
        .collect();

    let statistic_rows = sqlx::query(
        "SELECT index_name, non_unique, column_name, sub_part, index_type FROM information_schema.statistics \
         WHERE table_schema = ? AND table_name = ? ORDER BY index_name = 'PRIMARY' DESC, index_name, seq_in_index",
    )
    .bind(database)
    .bind(table)
    .fetch_all(pool)
    .await
    .map_err(DbError::metadata)?;
    let mut order: Vec<String> = Vec::new();
    let mut grouped: BTreeMap<String, IndexAccumulator> = BTreeMap::new();
    for row in &statistic_rows {
        let name = my_text(row, 0);
        let column = my_opt_text(row, 2).unwrap_or_else(|| String::from("(expression)"));
        let column = match my_number::<u64>(row, 3) {
            Some(prefix) => format!("{column}({prefix})"),
            None => column,
        };
        let entry = grouped.entry(name.clone()).or_insert_with(|| {
            order.push(name.clone());
            IndexAccumulator {
                unique: my_number::<i64>(row, 1).unwrap_or(1) == 0,
                method: my_text(row, 4).to_ascii_lowercase(),
                columns: Vec::new(),
            }
        });
        entry.columns.push(column);
    }
    let sizes = index_sizes(pool, database, table).await;
    let indexes: Vec<IndexDefinition> = order
        .iter()
        .filter_map(|name| {
            let entry = grouped.remove(name)?;
            Some(IndexDefinition {
                primary: name == "PRIMARY",
                name: name.as_str().into(),
                columns: names(entry.columns),
                unique: entry.unique,
                method: entry.method.into(),
                size: sizes
                    .get(name)
                    .map_or_else(|| String::from(NOT_APPLICABLE), |bytes| pretty_size(*bytes))
                    .into(),
                scans: 0,
            })
        })
        .collect();

    let foreign_rows = sqlx::query(
        "SELECT k.constraint_name, k.column_name, k.referenced_table_schema, k.referenced_table_name, \
         k.referenced_column_name, r.update_rule, r.delete_rule \
         FROM information_schema.key_column_usage k \
         JOIN information_schema.referential_constraints r \
           ON r.constraint_schema = k.constraint_schema AND r.constraint_name = k.constraint_name AND r.table_name = k.table_name \
         WHERE k.table_schema = ? AND k.table_name = ? AND k.referenced_table_name IS NOT NULL \
         ORDER BY k.constraint_name, k.ordinal_position",
    )
    .bind(database)
    .bind(table)
    .fetch_all(pool)
    .await
    .map_err(DbError::metadata)?;
    let mut foreign_keys: Vec<ForeignKeyDefinition> = Vec::new();
    for row in &foreign_rows {
        let name = my_text(row, 0);
        let references = format!("{}.{}", my_text(row, 2), my_text(row, 3));
        if foreign_keys.last().is_none_or(|key| *key.name != *name) {
            foreign_keys.push(ForeignKeyDefinition {
                name: name.into(),
                columns: Vec::new(),
                references_table: references.into(),
                references_columns: Vec::new(),
                on_update: referential_action(&my_text(row, 5)),
                on_delete: referential_action(&my_text(row, 6)),
            });
        }
        if let Some(key) = foreign_keys.last_mut() {
            key.columns.push(my_text(row, 1).into());
            key.references_columns.push(my_text(row, 4).into());
        }
    }
    link_keys(&mut columns, &indexes, &foreign_keys, database);

    let mut constraints: Vec<ConstraintDefinition> = indexes
        .iter()
        .filter(|index| index.unique && !index.primary)
        .map(|index| unique_constraint(&index.name, &index.columns))
        .collect();
    let checks = sqlx::query(
        "SELECT c.constraint_name, c.check_clause FROM information_schema.check_constraints c \
         JOIN information_schema.table_constraints t \
           ON t.constraint_schema = c.constraint_schema AND t.constraint_name = c.constraint_name \
         WHERE t.table_schema = ? AND t.table_name = ? AND t.constraint_type = 'CHECK' ORDER BY c.constraint_name",
    )
    .bind(database)
    .bind(table)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    constraints.extend(checks.iter().map(|row| ConstraintDefinition {
        name: my_text(row, 0).into(),
        kind: ConstraintKind::Check,
        definition: format!("CHECK ({})", my_text(row, 1)).into(),
    }));

    let trigger_rows = sqlx::query(
        "SELECT trigger_name, action_timing, event_manipulation, action_statement FROM information_schema.triggers \
         WHERE event_object_schema = ? AND event_object_table = ? ORDER BY trigger_name",
    )
    .bind(database)
    .bind(table)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    let triggers: Vec<TriggerDefinition> = trigger_rows
        .iter()
        .map(|row| TriggerDefinition {
            name: my_text(row, 0).into(),
            timing: trigger_timing(&my_text(row, 1)),
            events: vec![my_text(row, 2).into()],
            function: collapse_whitespace(&my_text(row, 3)).into(),
            enabled: true,
        })
        .collect();

    let qualified = quote::qualified(Backend::MySql, database, table);
    let created = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SHOW CREATE TABLE {qualified}"
    )))
    .fetch_one(pool)
    .await
    .map_err(DbError::metadata)?;
    let mut ddl = format!("{};", my_text(&created, 1));
    for row in &trigger_rows {
        ddl.push_str(&format!(
            "\n\nCREATE TRIGGER {} {} {} ON {qualified} FOR EACH ROW {};",
            quote::identifier(Backend::MySql, &my_text(row, 0)),
            my_text(row, 1),
            my_text(row, 2),
            my_text(row, 3).trim_end_matches(';')
        ));
    }

    let mut stats = empty_stats(rows, NOT_APPLICABLE);
    if let (Some(data), Some(index)) = (data, index_bytes) {
        stats.total_size = pretty_size(data + index).into();
        stats.table_size = pretty_size(data).into();
        stats.index_size = pretty_size(index).into();
    }

    Ok(TableStructure {
        connection: ConnectionId(0),
        schema: database.into(),
        name: table.into(),
        kind,
        owner: NOT_APPLICABLE.into(),
        comment: comment.map(Arc::from),
        columns,
        indexes,
        foreign_keys,
        constraints,
        triggers,
        stats,
        ddl: ddl.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_drop_mariadb_null_markers_and_show_auto_increment() {
        assert_eq!(column_default(Some(String::from("NULL")), ""), None);
        assert_eq!(
            column_default(None, "auto_increment").as_deref(),
            Some("AUTO_INCREMENT")
        );
        assert_eq!(
            column_default(Some(String::from("'x'")), "").as_deref(),
            Some("'x'")
        );
    }
}
