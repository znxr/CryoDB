use std::sync::Arc;

use domain::{
    ColumnDefinition, ConnectionId, ConstraintDefinition, ConstraintKind, ForeignKeyDefinition,
    IndexDefinition, TableKind, TableStats, TableStructure, TriggerDefinition, TriggerTiming,
};
use sqlx::{
    PgPool,
    postgres::types::Oid,
    types::chrono::{DateTime, Utc},
};

use super::{
    common::{NEVER, NOT_APPLICABLE, link_keys, names, referential_action},
    pg_ddl::{DdlColumn, DdlTrigger, PgDdl},
};
use crate::error::DbError;

type RelationRow = (
    Oid,
    String,
    Option<String>,
    Option<String>,
    Option<f64>,
    String,
);
type ColumnRow = (
    i32,
    String,
    String,
    String,
    bool,
    Option<String>,
    Option<String>,
);
type IndexRow = (String, bool, bool, String, Vec<String>, String, bool);
type ForeignKeyRow = (
    String,
    Vec<String>,
    String,
    String,
    Vec<String>,
    String,
    String,
    String,
);
type ConstraintRow = (String, String, String, String);
type TriggerRow = (String, i32, String, bool, Vec<String>, String, String);
type StatsRow = (
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<DateTime<Utc>>,
    Option<DateTime<Utc>>,
    Option<DateTime<Utc>>,
    Option<DateTime<Utc>>,
);

pub(crate) fn trigger_shape(tgtype: i32, columns: &[String]) -> (TriggerTiming, Vec<String>) {
    let timing = if tgtype & 64 != 0 {
        TriggerTiming::InsteadOf
    } else if tgtype & 2 != 0 {
        TriggerTiming::Before
    } else {
        TriggerTiming::After
    };
    let mut events = Vec::new();
    if tgtype & 4 != 0 {
        events.push(String::from("INSERT"));
    }
    if tgtype & 16 != 0 {
        events.push(if columns.is_empty() {
            String::from("UPDATE")
        } else {
            format!("UPDATE OF {}", columns.join(", "))
        });
    }
    if tgtype & 8 != 0 {
        events.push(String::from("DELETE"));
    }
    if tgtype & 32 != 0 {
        events.push(String::from("TRUNCATE"));
    }
    (timing, events)
}

pub(crate) fn maintenance(
    manual: Option<DateTime<Utc>>,
    auto: Option<DateTime<Utc>>,
    label: &str,
) -> String {
    let stamp = |at: DateTime<Utc>| at.format("%Y-%m-%d %H:%M:%S").to_string();
    match (manual, auto) {
        (Some(manual), Some(auto)) if auto > manual => format!("{} (auto{label})", stamp(auto)),
        (Some(manual), _) => stamp(manual),
        (None, Some(auto)) => format!("{} (auto{label})", stamp(auto)),
        (None, None) => String::from(NEVER),
    }
}

fn table_kind(code: &str) -> TableKind {
    match code {
        "v" => TableKind::View,
        "m" => TableKind::MaterializedView,
        _ => TableKind::Table,
    }
}

fn non_negative(value: Option<i64>) -> u64 {
    value
        .and_then(|value| u64::try_from(value).ok())
        .unwrap_or(0)
}

async fn indexes(pool: &PgPool, oid: Oid) -> Result<Vec<IndexRow>, DbError> {
    let detailed = sqlx::query_as(
        "SELECT i.relname::text, ix.indisunique, ix.indisprimary, am.amname::text, \
         ARRAY(SELECT pg_get_indexdef(ix.indexrelid, k, true) FROM generate_series(1, ix.indnatts::int4) AS k ORDER BY k), \
         pg_get_indexdef(ix.indexrelid), \
         EXISTS (SELECT 1 FROM pg_constraint con WHERE con.conindid = ix.indexrelid AND con.conrelid = ix.indrelid AND con.contype IN ('p', 'u', 'x')) \
         FROM pg_index ix JOIN pg_class i ON i.oid = ix.indexrelid JOIN pg_am am ON am.oid = i.relam \
         WHERE ix.indrelid = $1 ORDER BY ix.indisprimary DESC, i.relname",
    )
    .bind(oid)
    .fetch_all(pool)
    .await;
    if let Ok(rows) = detailed {
        return Ok(rows);
    }
    sqlx::query_as(
        "SELECT i.relname::text, ix.indisunique, ix.indisprimary, 'btree', \
         ARRAY(SELECT a.attname::text FROM pg_attribute a WHERE a.attrelid = ix.indrelid AND a.attnum = ANY(ix.indkey) ORDER BY a.attnum), \
         '', true \
         FROM pg_index ix JOIN pg_class i ON i.oid = ix.indexrelid \
         WHERE ix.indrelid = $1 ORDER BY ix.indisprimary DESC, i.relname",
    )
    .bind(oid)
    .fetch_all(pool)
    .await
    .map_err(DbError::metadata)
}

async fn stats(pool: &PgPool, oid: Oid, kind: TableKind, rows: u64) -> TableStats {
    let sizes: Option<(String, String, String, String)> = sqlx::query_as(
        "SELECT pg_size_pretty(pg_total_relation_size($1)), pg_size_pretty(pg_relation_size($1)), \
         pg_size_pretty(pg_indexes_size($1)), \
         pg_size_pretty(COALESCE(pg_total_relation_size(NULLIF((SELECT reltoastrelid FROM pg_class WHERE oid = $1), 0)), 0)::bigint)",
    )
    .bind(oid)
    .fetch_one(pool)
    .await
    .ok();
    let activity: Option<StatsRow> = sqlx::query_as(
        "SELECT seq_scan, idx_scan, n_live_tup, n_dead_tup, last_vacuum, last_autovacuum, last_analyze, last_autoanalyze \
         FROM pg_stat_all_tables WHERE relid = $1",
    )
    .bind(oid)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten();
    let (total, table, index, toast) = sizes.unwrap_or_else(|| {
        let na = String::from(NOT_APPLICABLE);
        (na.clone(), na.clone(), na.clone(), na)
    });
    let mut stats = TableStats {
        rows_estimate: rows,
        total_size: total.into(),
        table_size: table.into(),
        index_size: index.into(),
        toast_size: toast.into(),
        seq_scans: 0,
        index_scans: 0,
        live_tuples: rows,
        dead_tuples: 0,
        last_vacuum: if kind == TableKind::View {
            NOT_APPLICABLE
        } else {
            NEVER
        }
        .into(),
        last_analyze: if kind == TableKind::View {
            NOT_APPLICABLE
        } else {
            NEVER
        }
        .into(),
    };
    if let Some((seq, idx, live, dead, vacuum, autovacuum, analyze, autoanalyze)) = activity {
        stats.seq_scans = non_negative(seq);
        stats.index_scans = non_negative(idx);
        stats.live_tuples = non_negative(live);
        stats.dead_tuples = non_negative(dead);
        stats.last_vacuum = maintenance(vacuum, autovacuum, "vacuum").into();
        stats.last_analyze = maintenance(analyze, autoanalyze, "analyze").into();
    }
    stats
}

pub(crate) async fn load(
    pool: &PgPool,
    schema: &str,
    table: &str,
) -> Result<TableStructure, DbError> {
    let relation: RelationRow = sqlx::query_as(
        "SELECT c.oid, c.relkind::text, pg_get_userbyid(c.relowner)::text, \
         obj_description(c.oid, 'pg_class'), c.reltuples::float8, quote_ident(n.nspname) || '.' || quote_ident(c.relname) \
         FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind IN ('r', 'p', 'v', 'm', 'f')",
    )
    .bind(schema)
    .bind(table)
    .fetch_optional(pool)
    .await
    .map_err(DbError::metadata)?
    .ok_or_else(|| DbError::NotFound(format!("Table {schema}.{table}")))?;
    let (oid, relkind, owner, comment, reltuples, qualified) = relation;
    let kind = table_kind(&relkind);
    let rows = reltuples
        .filter(|rows| rows.is_finite() && *rows > 0.0)
        .map_or(0, |rows| rows.round() as u64);

    let column_rows: Vec<ColumnRow> = sqlx::query_as(
        "SELECT a.attnum::int4, a.attname::text, quote_ident(a.attname), format_type(a.atttypid, a.atttypmod), \
         NOT a.attnotnull, pg_get_expr(d.adbin, d.adrelid), col_description(a.attrelid, a.attnum::int4) \
         FROM pg_attribute a LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
         WHERE a.attrelid = $1 AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum",
    )
    .bind(oid)
    .fetch_all(pool)
    .await
    .map_err(DbError::metadata)?;

    let index_rows = indexes(pool, oid).await?;
    let usage: Vec<(String, String, Option<i64>)> = sqlx::query_as(
        "SELECT indexrelname::text, pg_size_pretty(pg_relation_size(indexrelid)), idx_scan \
         FROM pg_stat_all_indexes WHERE relid = $1",
    )
    .bind(oid)
    .fetch_all(pool)
    .await
    .unwrap_or_default();

    let foreign_rows: Vec<ForeignKeyRow> = sqlx::query_as(
        "SELECT con.conname::text, \
         ARRAY(SELECT a.attname::text FROM unnest(con.conkey) WITH ORDINALITY AS k(attnum, ord) \
               JOIN pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = k.attnum ORDER BY k.ord), \
         fn.nspname::text, fc.relname::text, \
         ARRAY(SELECT a.attname::text FROM unnest(con.confkey) WITH ORDINALITY AS k(attnum, ord) \
               JOIN pg_attribute a ON a.attrelid = con.confrelid AND a.attnum = k.attnum ORDER BY k.ord), \
         con.confdeltype::text, con.confupdtype::text, pg_get_constraintdef(con.oid, true) \
         FROM pg_constraint con JOIN pg_class fc ON fc.oid = con.confrelid \
         JOIN pg_namespace fn ON fn.oid = fc.relnamespace \
         WHERE con.conrelid = $1 AND con.contype = 'f' ORDER BY con.conname",
    )
    .bind(oid)
    .fetch_all(pool)
    .await
    .map_err(DbError::metadata)?;

    let constraint_rows: Vec<ConstraintRow> = sqlx::query_as(
        "SELECT conname::text, contype::text, pg_get_constraintdef(oid, true), quote_ident(conname) \
         FROM pg_constraint WHERE conrelid = $1 AND contype IN ('p', 'u', 'c', 'x') \
         ORDER BY CASE contype WHEN 'p' THEN 0 WHEN 'u' THEN 1 WHEN 'c' THEN 2 ELSE 3 END, conname",
    )
    .bind(oid)
    .fetch_all(pool)
    .await
    .map_err(DbError::metadata)?;

    let trigger_rows: Vec<TriggerRow> = sqlx::query_as(
        "SELECT t.tgname::text, t.tgtype::int4, quote_ident(pn.nspname) || '.' || quote_ident(p.proname) || '()', \
         t.tgenabled::text <> 'D', \
         ARRAY(SELECT a.attname::text FROM pg_attribute a WHERE a.attrelid = t.tgrelid AND a.attnum = ANY(t.tgattr) ORDER BY a.attnum), \
         pg_get_triggerdef(t.oid, true), quote_ident(t.tgname) \
         FROM pg_trigger t JOIN pg_proc p ON p.oid = t.tgfoid JOIN pg_namespace pn ON pn.oid = p.pronamespace \
         WHERE t.tgrelid = $1 AND NOT t.tgisinternal ORDER BY t.tgname",
    )
    .bind(oid)
    .fetch_all(pool)
    .await
    .unwrap_or_default();

    let view_definition: Option<String> = if kind == TableKind::Table {
        None
    } else {
        sqlx::query_scalar("SELECT pg_get_viewdef($1, true)")
            .bind(oid)
            .fetch_one(pool)
            .await
            .ok()
    };

    let mut columns: Vec<ColumnDefinition> = column_rows
        .iter()
        .map(
            |(position, name, _, data_type, nullable, default, comment)| ColumnDefinition {
                position: u16::try_from(*position).unwrap_or(u16::MAX),
                name: name.as_str().into(),
                data_type: data_type.as_str().into(),
                nullable: *nullable,
                default: default.as_deref().map(Into::into),
                primary_key: false,
                unique: false,
                foreign_key: None,
                comment: comment.as_deref().map(Into::into),
            },
        )
        .collect();

    let indexes: Vec<IndexDefinition> = index_rows
        .iter()
        .map(|(name, unique, primary, method, keys, _, _)| {
            let (size, scans) = usage
                .iter()
                .find(|(index, _, _)| index == name)
                .map_or((String::from(NOT_APPLICABLE), 0), |(_, size, scans)| {
                    (size.clone(), non_negative(*scans))
                });
            IndexDefinition {
                name: name.as_str().into(),
                columns: names(keys.iter().cloned()),
                unique: *unique,
                primary: *primary,
                method: method.as_str().into(),
                size: size.into(),
                scans,
            }
        })
        .collect();

    let foreign_keys: Vec<ForeignKeyDefinition> = foreign_rows
        .iter()
        .map(
            |(name, local, ref_schema, ref_table, remote, on_delete, on_update, _)| {
                ForeignKeyDefinition {
                    name: name.as_str().into(),
                    columns: names(local.iter().cloned()),
                    references_table: format!("{ref_schema}.{ref_table}").into(),
                    references_columns: names(remote.iter().cloned()),
                    on_delete: referential_action(on_delete),
                    on_update: referential_action(on_update),
                }
            },
        )
        .collect();
    link_keys(&mut columns, &indexes, &foreign_keys, schema);

    let constraints: Vec<ConstraintDefinition> = constraint_rows
        .iter()
        .filter_map(|(name, kind, definition, _)| {
            let kind = match kind.as_str() {
                "u" => ConstraintKind::Unique,
                "c" => ConstraintKind::Check,
                "x" => ConstraintKind::Exclusion,
                _ => return None,
            };
            Some(ConstraintDefinition {
                name: name.as_str().into(),
                kind,
                definition: definition.as_str().into(),
            })
        })
        .collect();

    let triggers: Vec<TriggerDefinition> = trigger_rows
        .iter()
        .map(|(name, tgtype, function, enabled, update_columns, _, _)| {
            let (timing, events) = trigger_shape(*tgtype, update_columns);
            TriggerDefinition {
                name: name.as_str().into(),
                timing,
                events: names(events),
                function: function.as_str().into(),
                enabled: *enabled,
            }
        })
        .collect();

    let mut ddl_constraints: Vec<(&str, &str)> = constraint_rows
        .iter()
        .map(|(_, _, definition, quoted)| (quoted.as_str(), definition.as_str()))
        .collect();
    let foreign_quoted: Vec<String> = foreign_rows
        .iter()
        .map(|(name, ..)| quote_identifier(name))
        .collect();
    ddl_constraints.extend(
        foreign_rows
            .iter()
            .zip(&foreign_quoted)
            .map(|(row, quoted)| (quoted.as_str(), row.7.as_str())),
    );
    let ddl = PgDdl {
        qualified: &qualified,
        kind,
        owner: owner.as_deref().unwrap_or_default(),
        comment: comment.as_deref(),
        columns: column_rows
            .iter()
            .zip(&columns)
            .map(|(row, definition)| DdlColumn {
                quoted: &row.2,
                definition,
            })
            .collect(),
        constraints: ddl_constraints,
        indexes: index_rows
            .iter()
            .filter(|row| !row.6)
            .map(|row| row.5.as_str())
            .collect(),
        triggers: trigger_rows
            .iter()
            .map(|row| DdlTrigger {
                quoted: &row.6,
                definition: &row.5,
                enabled: row.3,
            })
            .collect(),
        view_definition: view_definition.as_deref(),
    }
    .render();

    Ok(TableStructure {
        connection: ConnectionId(0),
        schema: schema.into(),
        name: table.into(),
        kind,
        owner: owner.unwrap_or_else(|| String::from(NOT_APPLICABLE)).into(),
        comment: comment.map(Arc::from),
        columns,
        indexes,
        foreign_keys,
        constraints,
        triggers,
        stats: stats(pool, oid, kind, rows).await,
        ddl: ddl.into(),
    })
}

fn quote_identifier(name: &str) -> String {
    let simple = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if simple {
        name.to_owned()
    } else {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
}

#[cfg(test)]
mod tests {
    use sqlx::types::chrono::TimeZone;

    use super::*;

    #[test]
    fn trigger_bits_decode_into_timing_and_events() {
        let (timing, events) = trigger_shape(2 | 4 | 16, &[String::from("email")]);
        assert_eq!(timing, TriggerTiming::Before);
        assert_eq!(events, ["INSERT", "UPDATE OF email"]);
        let (timing, events) = trigger_shape(4 | 8 | 16, &[]);
        assert_eq!(timing, TriggerTiming::After);
        assert_eq!(events, ["INSERT", "UPDATE", "DELETE"]);
        assert_eq!(trigger_shape(64 | 4, &[]).0, TriggerTiming::InsteadOf);
    }

    #[test]
    fn maintenance_prefers_the_latest_run() {
        let early = Utc.with_ymd_and_hms(2026, 10, 24, 1, 0, 0).single();
        let late = Utc.with_ymd_and_hms(2026, 10, 24, 3, 12, 45).single();
        assert_eq!(
            maintenance(early, late, "vacuum"),
            "2026-10-24 03:12:45 (autovacuum)"
        );
        assert_eq!(maintenance(late, early, "vacuum"), "2026-10-24 03:12:45");
        assert_eq!(maintenance(None, None, "analyze"), NEVER);
    }

    #[test]
    fn identifiers_are_quoted_only_when_needed() {
        assert_eq!(quote_identifier("users_pkey"), "users_pkey");
        assert_eq!(quote_identifier("Mixed"), "\"Mixed\"");
    }
}
