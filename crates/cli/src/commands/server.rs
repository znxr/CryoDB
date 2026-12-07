use std::time::Instant;

use db::{CancelToken, Client, ExecuteOptions, Output};
use domain::{DriverKind, ObjectKind, SchemaObject, Value};
use engine::edits::string_literal;
use serde_json::json;

use crate::{
    commands::{bounded, catalog, connect, query::grid},
    error::CliError,
    output::{Grid, Printer, plain, text},
    target::Target,
};

const PG_SCHEMAS: &str =
    "(n.nspname = 'public' OR (n.nspname NOT LIKE 'pg_%' AND n.nspname <> 'information_schema'))";

enum Family {
    Postgres,
    MySql,
    Sqlite,
    Other,
}

fn family(driver: DriverKind) -> Family {
    match driver {
        DriverKind::Postgres | DriverKind::CockroachDb => Family::Postgres,
        DriverKind::MySql | DriverKind::MariaDb => Family::MySql,
        DriverKind::Sqlite => Family::Sqlite,
        _ => Family::Other,
    }
}

pub fn rows(
    client: &Client,
    target: &Target,
    sql: &str,
    limit: Option<usize>,
) -> Result<Grid, CliError> {
    let options = ExecuteOptions {
        row_limit: limit,
        read_only: target.read_only,
        database: target.database.clone(),
        continue_on_error: false,
        collect_warnings: false,
        single_statement: true,
    };
    let outcomes = bounded(
        target.timeout,
        client.execute(sql, options, CancelToken::new()),
    )?;
    let Some(outcome) = outcomes.into_iter().next() else {
        return Ok(Grid::new(&[]));
    };
    match outcome.output {
        Ok(Output::Rows(result)) => {
            let mut grid = grid(result.as_ref());
            grid.blank_nulls = true;
            Ok(grid)
        }
        Ok(Output::Affected(count)) => {
            let mut grid = Grid::new(&["affected"]);
            grid.push(vec![Value::Int(i64::try_from(count).unwrap_or(i64::MAX))]);
            Ok(grid)
        }
        Err(error) => Err(CliError::query(&error)),
    }
}

fn first(grid: &Grid) -> Option<&Value> {
    grid.rows.first().and_then(|row| row.first())
}

fn number(value: Option<&Value>) -> i64 {
    match value {
        Some(Value::Int(number)) => *number,
        Some(Value::Float(number)) => *number as i64,
        Some(Value::Text(text)) => text.trim().parse().unwrap_or_default(),
        _ => 0,
    }
}

fn with_client<T>(
    target: &Target,
    work: impl FnOnce(&Client) -> Result<T, CliError>,
) -> Result<T, CliError> {
    let client = connect(target)?;
    let result = work(&client);
    crate::commands::release(&client);
    result
}

pub fn value(target: &Target, printer: &Printer, sql: &str) -> Result<(), CliError> {
    let grid = with_client(target, |client| rows(client, target, sql, Some(1)))?;
    let value = first(&grid).cloned().unwrap_or(Value::Null);
    if printer.is_json() {
        return printer.ok(json!({ "value": crate::output::value_json(&value) }));
    }
    match value {
        Value::Null => printer.line(""),
        value => printer.line(&plain(&value)),
    }
}

pub fn server_info(target: &Target, printer: &Printer) -> Result<(), CliError> {
    let sql = match family(target.driver()) {
        Family::Postgres => Some(String::from(
            "SELECT version() AS server_version, current_user AS current_user_name, current_database() AS current_database_name, pg_encoding_to_char(encoding) AS database_encoding, datcollate AS database_collation, current_setting('TIMEZONE') AS session_timezone FROM pg_database WHERE datname = current_database()",
        )),
        Family::MySql => Some(String::from(
            "SELECT VERSION() AS server_version, CURRENT_USER() AS current_user_name, DATABASE() AS current_database_name, @@character_set_database AS database_encoding, @@collation_database AS database_collation, @@session.time_zone AS session_timezone",
        )),
        Family::Sqlite => Some(String::from(
            "SELECT sqlite_version() AS server_version, '' AS current_user_name, 'main' AS current_database_name, 'UTF-8' AS database_encoding, '' AS database_collation, '' AS session_timezone",
        )),
        Family::Other => None,
    };
    let grid = with_client(target, |client| match &sql {
        Some(sql) => rows(client, target, sql, Some(1)),
        None => {
            let version = bounded(target.timeout, client.server_version())?;
            let mut grid = Grid::new(&[
                "server_version",
                "driver",
                "endpoint",
                "current_database_name",
                "read_only",
            ]);
            grid.push(vec![
                text(version.to_string()),
                text(target.driver().name()),
                text(client.endpoint()),
                crate::output::optional(client.default_database()),
                Value::Bool(client.is_read_only()),
            ]);
            Ok(grid)
        }
    })?;
    printer.grid(&grid)
}

pub fn health(target: &Target, printer: &Printer) -> Result<(), CliError> {
    let started = Instant::now();
    let client = connect(target)?;
    let connect_ms = started.elapsed().as_millis();
    let result = (|| {
        let started = Instant::now();
        bounded(target.timeout, client.ping())?;
        let query_ms = started.elapsed().as_millis();
        let started = Instant::now();
        let objects = catalog::load_catalog(&client, target)?;
        let metadata_ms = started.elapsed().as_millis();
        let visible = crate::commands::relations(&objects).len();
        Ok::<_, CliError>((query_ms, metadata_ms, visible))
    })();
    let version = bounded(target.timeout, client.server_version())
        .map(|version| version.to_string())
        .unwrap_or_default();
    crate::commands::release(&client);
    let (query_ms, metadata_ms, visible) = result?;
    let mut grid = Grid::new(&["check", "status", "ms", "detail"]);
    let ms = |value: u128| Value::Int(i64::try_from(value).unwrap_or(i64::MAX));
    grid.push(vec![
        text("connect"),
        text("ok"),
        ms(connect_ms),
        text(target.label.as_str()),
    ]);
    grid.push(vec![text("query"), text("ok"), ms(query_ms), text(version)]);
    grid.push(vec![
        text("metadata"),
        text("ok"),
        ms(metadata_ms),
        text(format!("{visible} visible objects")),
    ]);
    printer.grid(&grid)
}

pub fn size(target: &Target, printer: &Printer) -> Result<(), CliError> {
    let grid = with_client(target, |client| match family(target.driver()) {
        Family::Postgres => rows(
            client,
            target,
            &format!(
                "SELECT 'database' AS size_scope, 'database' AS object_type, current_database() AS object_name, pg_database_size(current_database())::bigint AS total_size_bytes, NULL::bigint AS data_size_bytes, NULL::bigint AS index_size_bytes, NULL::bigint AS approx_rows UNION ALL SELECT 'table' AS size_scope, CASE c.relkind WHEN 'r' THEN 'table' WHEN 'p' THEN 'partitioned_table' WHEN 'v' THEN 'view' WHEN 'm' THEN 'materialized_view' WHEN 'f' THEN 'foreign_table' ELSE 'relation' END AS object_type, n.nspname || '.' || c.relname AS object_name, pg_total_relation_size(c.oid)::bigint AS total_size_bytes, pg_relation_size(c.oid)::bigint AS data_size_bytes, pg_indexes_size(c.oid)::bigint AS index_size_bytes, GREATEST(c.reltuples, 0)::bigint AS approx_rows FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE {PG_SCHEMAS} AND c.relkind IN ('r', 'p', 'v', 'm', 'f') ORDER BY CASE WHEN size_scope = 'database' THEN 0 ELSE 1 END, object_name"
            ),
            None,
        ),
        Family::MySql => {
            let schema = string_literal(
                target.driver(),
                target.database.as_deref().unwrap_or_default(),
            );
            rows(
                client,
                target,
                &format!(
                    "SELECT 'database' AS size_scope, 'database' AS object_type, {schema} AS object_name, SUM(COALESCE(data_length, 0) + COALESCE(index_length, 0)) AS total_size_bytes, SUM(COALESCE(data_length, 0)) AS data_size_bytes, SUM(COALESCE(index_length, 0)) AS index_size_bytes, SUM(COALESCE(table_rows, 0)) AS approx_rows FROM information_schema.tables WHERE table_schema = {schema} UNION ALL SELECT 'table' AS size_scope, LOWER(table_type) AS object_type, table_name AS object_name, COALESCE(data_length, 0) + COALESCE(index_length, 0) AS total_size_bytes, COALESCE(data_length, 0) AS data_size_bytes, COALESCE(index_length, 0) AS index_size_bytes, COALESCE(table_rows, 0) AS approx_rows FROM information_schema.tables WHERE table_schema = {schema} ORDER BY CASE WHEN size_scope = 'database' THEN 0 ELSE 1 END, object_name"
                ),
                None,
            )
        }
        Family::Sqlite => sqlite_size(client, target),
        Family::Other => Err(CliError::usage(format!(
            "`size` is not available for {} connections.",
            target.driver().name()
        ))),
    })?;
    printer.grid(&grid)
}

fn sqlite_size(client: &Client, target: &Target) -> Result<Grid, CliError> {
    let pragma = |name: &str| {
        rows(client, target, &format!("PRAGMA {name}"), Some(1)).map(|grid| number(first(&grid)))
    };
    let page_count = pragma("page_count")?;
    let page_size = pragma("page_size")?;
    let freelist = pragma("freelist_count")?;
    let tables = rows(
        client,
        target,
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        None,
    )?;
    let stats = rows(
        client,
        target,
        "SELECT name, SUM(pgsize) AS bytes FROM dbstat GROUP BY name",
        None,
    )
    .ok();
    let mut grid = Grid::new(&[
        "size_scope",
        "object_type",
        "object_name",
        "total_size_bytes",
        "data_size_bytes",
        "index_size_bytes",
        "approx_rows",
        "row_count_kind",
    ]);
    grid.push(vec![
        text("database"),
        text("database"),
        text("main"),
        Value::Int(page_count.saturating_mul(page_size)),
        Value::Int(
            page_count
                .saturating_sub(freelist)
                .saturating_mul(page_size),
        ),
        Value::Null,
        Value::Null,
        text("database_page_count"),
    ]);
    for row in &tables.rows {
        let name = row.first().map(plain).unwrap_or_default();
        let count = rows(
            client,
            target,
            &format!(
                "SELECT COUNT(*) FROM {}",
                engine::sql_text::quote_ident(DriverKind::Sqlite, &name)
            ),
            Some(1),
        )
        .map(|grid| number(first(&grid)))?;
        let bytes = stats
            .as_ref()
            .and_then(|stats| {
                stats
                    .rows
                    .iter()
                    .find(|row| row.first().map(plain).as_deref() == Some(name.as_str()))
                    .map(|row| number(row.get(1)))
            })
            .filter(|bytes| *bytes > 0);
        let size = bytes.map(Value::Int).unwrap_or(Value::Null);
        grid.push(vec![
            text("table"),
            text("table"),
            text(name),
            size.clone(),
            size,
            Value::Null,
            Value::Int(count),
            text("exact_count"),
        ]);
    }
    Ok(grid)
}

pub fn search(target: &Target, printer: &Printer, needle: &str) -> Result<(), CliError> {
    let needle = needle.trim();
    if needle.is_empty() {
        return Err(CliError::usage("Search text cannot be empty."));
    }
    let driver = target.driver();
    let pattern = string_literal(driver, &format!("%{needle}%"));
    let grid = with_client(target, |client| match family(driver) {
        Family::Postgres => rows(
            client,
            target,
            &format!(
                "SELECT 'schema' AS object_type, n.nspname AS object_name, '' AS parent_object, '' AS details FROM pg_namespace n WHERE {PG_SCHEMAS} AND n.nspname ILIKE {pattern} UNION ALL SELECT CASE c.relkind WHEN 'r' THEN 'table' WHEN 'p' THEN 'table' WHEN 'v' THEN 'view' WHEN 'm' THEN 'materialized_view' WHEN 'f' THEN 'foreign_table' ELSE 'relation' END, c.relname, n.nspname, '' FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE {PG_SCHEMAS} AND c.relkind IN ('r', 'p', 'v', 'm', 'f') AND c.relname ILIKE {pattern} UNION ALL SELECT 'column', c.column_name, c.table_schema || '.' || c.table_name, c.data_type FROM information_schema.columns c WHERE (c.table_schema = 'public' OR (c.table_schema NOT LIKE 'pg_%' AND c.table_schema <> 'information_schema')) AND c.column_name ILIKE {pattern} UNION ALL SELECT 'index', i.indexname, i.schemaname || '.' || i.tablename, i.indexdef FROM pg_indexes i WHERE (i.schemaname = 'public' OR (i.schemaname NOT LIKE 'pg_%' AND i.schemaname <> 'information_schema')) AND i.indexname ILIKE {pattern} UNION ALL SELECT CASE p.prokind WHEN 'p' THEN 'procedure' ELSE 'function' END, p.proname, n.nspname, pg_get_function_identity_arguments(p.oid) FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace WHERE {PG_SCHEMAS} AND p.proname ILIKE {pattern} UNION ALL SELECT 'trigger', tg.tgname, ns.nspname || '.' || cls.relname, pg_get_triggerdef(tg.oid) FROM pg_trigger tg JOIN pg_class cls ON cls.oid = tg.tgrelid JOIN pg_namespace ns ON ns.oid = cls.relnamespace WHERE NOT tg.tgisinternal AND tg.tgname ILIKE {pattern} UNION ALL SELECT CASE con.contype WHEN 'f' THEN 'foreign_key' WHEN 'p' THEN 'primary_key' WHEN 'u' THEN 'unique' WHEN 'c' THEN 'check' WHEN 'x' THEN 'exclusion' ELSE 'constraint' END, con.conname, ns.nspname || '.' || cls.relname, pg_get_constraintdef(con.oid) FROM pg_constraint con JOIN pg_class cls ON cls.oid = con.conrelid JOIN pg_namespace ns ON ns.oid = cls.relnamespace WHERE con.conname ILIKE {pattern} ORDER BY 1, 3, 2"
            ),
            None,
        ),
        Family::MySql => {
            let schema = string_literal(driver, target.database.as_deref().unwrap_or_default());
            rows(
                client,
                target,
                &format!(
                    "SELECT 'schema' AS object_type, schema_name AS object_name, '' AS parent_object, '' AS details FROM information_schema.schemata WHERE schema_name LIKE {pattern} UNION ALL SELECT 'table', table_name, table_schema, table_type FROM information_schema.tables WHERE table_schema = {schema} AND table_type = 'BASE TABLE' AND table_name LIKE {pattern} UNION ALL SELECT 'view', table_name, table_schema, table_type FROM information_schema.tables WHERE table_schema = {schema} AND table_type = 'VIEW' AND table_name LIKE {pattern} UNION ALL SELECT 'column', column_name, table_name, column_type FROM information_schema.columns WHERE table_schema = {schema} AND column_name LIKE {pattern} UNION ALL SELECT 'index', index_name, table_name, index_type FROM information_schema.statistics WHERE table_schema = {schema} AND index_name LIKE {pattern} UNION ALL SELECT LOWER(routine_type), routine_name, routine_schema, COALESCE(dtd_identifier, '') FROM information_schema.routines WHERE routine_schema = {schema} AND routine_name LIKE {pattern} UNION ALL SELECT 'trigger', trigger_name, event_object_table, CONCAT(action_timing, ' ', event_manipulation) FROM information_schema.triggers WHERE trigger_schema = {schema} AND trigger_name LIKE {pattern} UNION ALL SELECT LOWER(constraint_type), constraint_name, table_name, '' FROM information_schema.table_constraints WHERE table_schema = {schema} AND constraint_name LIKE {pattern} ORDER BY 1, 3, 2"
                ),
                None,
            )
        }
        Family::Sqlite => sqlite_search(client, target, needle, &pattern),
        Family::Other => {
            let objects = catalog::load_catalog(client, target)?;
            Ok(catalog_search(&objects, needle))
        }
    })?;
    printer.grid(&grid)
}

fn sqlite_search(
    client: &Client,
    target: &Target,
    needle: &str,
    pattern: &str,
) -> Result<Grid, CliError> {
    let mut grid = rows(
        client,
        target,
        &format!(
            "SELECT type AS object_type, name AS object_name, CASE WHEN type IN ('index', 'trigger') THEN COALESCE(tbl_name, '') ELSE '' END AS parent_object, COALESCE(sql, '') AS details FROM sqlite_master WHERE type IN ('table', 'view', 'index', 'trigger') AND name LIKE {pattern} ORDER BY type, name"
        ),
        None,
    )?;
    if grid.columns.is_empty() {
        grid.columns = ["object_type", "object_name", "parent_object", "details"]
            .map(String::from)
            .to_vec();
    }
    let lowered = needle.to_lowercase();
    let tables = rows(
        client,
        target,
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        None,
    )?;
    for table in &tables.rows {
        let table = table.first().map(plain).unwrap_or_default();
        let columns = rows(
            client,
            target,
            &format!(
                "SELECT name, type FROM pragma_table_info({}) ORDER BY cid",
                string_literal(DriverKind::Sqlite, &table)
            ),
            None,
        )?;
        for column in &columns.rows {
            let name = column.first().map(plain).unwrap_or_default();
            if name.to_lowercase().contains(&lowered) {
                grid.push(vec![
                    text("column"),
                    text(name),
                    text(table.as_str()),
                    column.get(1).cloned().unwrap_or(Value::Null),
                ]);
            }
        }
    }
    Ok(grid)
}

fn catalog_search(objects: &[SchemaObject], needle: &str) -> Grid {
    let lowered = needle.to_lowercase();
    let mut grid = Grid::new(&["object_type", "object_name", "parent_object", "details"]);
    fn walk(objects: &[SchemaObject], parent: &str, needle: &str, grid: &mut Grid) {
        for object in objects {
            if object.name.to_lowercase().contains(needle) && object.kind != ObjectKind::Group {
                grid.push(vec![
                    text(format!("{:?}", object.kind).to_lowercase()),
                    text(object.name.as_ref()),
                    text(parent),
                    crate::output::optional(object.detail.as_deref()),
                ]);
            }
            let next = if object.kind == ObjectKind::Group {
                parent
            } else {
                object.name.as_ref()
            };
            walk(&object.children, next, needle, grid);
        }
    }
    walk(objects, "", &lowered, &mut grid);
    grid
}
