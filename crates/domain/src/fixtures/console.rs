use crate::{ConsoleLevel, ConsoleLine};

const APP: &str = "Cryo";
const ASSISTANT: &str = "Assistant";
const CORE: &str = "Production · Core";
const WAREHOUSE: &str = "Analytics Warehouse";
const BILLING: &str = "Staging · Billing";
const CATALOG: &str = "Catalog Documents";
const CACHE: &str = "Cache · Sessions";
const LAKE: &str = "Events Lake";
const PLAYGROUND: &str = "Playground";
const ERP: &str = "Legacy ERP";

struct Seed {
    time: &'static str,
    level: ConsoleLevel,
    source: &'static str,
    message: &'static str,
    duration_ms: Option<u32>,
}

const fn line(
    time: &'static str,
    level: ConsoleLevel,
    source: &'static str,
    message: &'static str,
) -> Seed {
    Seed {
        time,
        level,
        source,
        message,
        duration_ms: None,
    }
}

const fn query(
    time: &'static str,
    source: &'static str,
    message: &'static str,
    duration_ms: u32,
) -> Seed {
    Seed {
        time,
        level: ConsoleLevel::Query,
        source,
        message,
        duration_ms: Some(duration_ms),
    }
}

const SEEDS: &[Seed] = &[
    line(
        "09:12:01.102",
        ConsoleLevel::Info,
        APP,
        "Cryo 0.1.0 started · workspace \"default\" · 8 connections",
    ),
    line(
        "09:12:01.140",
        ConsoleLevel::Debug,
        APP,
        "Loaded 6 credentials from the system keyring",
    ),
    line(
        "09:12:01.388",
        ConsoleLevel::Info,
        CORE,
        "Connecting to core-db.prod.internal:5432 as app_readonly (sslmode=verify-full)",
    ),
    line(
        "09:12:01.512",
        ConsoleLevel::Debug,
        CORE,
        "TLS 1.3 established · TLS_AES_256_GCM_SHA384 · CN=core-db.prod.internal",
    ),
    line(
        "09:12:01.604",
        ConsoleLevel::Info,
        CORE,
        "Connected · PostgreSQL 16.4 on x86_64-pc-linux-gnu · backend pid 48211",
    ),
    query("09:12:01.611", CORE, "SET application_name = 'Cryo'", 1),
    query(
        "09:12:01.619",
        CORE,
        "SET search_path TO public, analytics",
        1,
    ),
    query(
        "09:12:01.627",
        CORE,
        "SET default_transaction_read_only = on",
        1,
    ),
    line(
        "09:12:01.630",
        ConsoleLevel::Info,
        CORE,
        "Session is read-only · write statements need approval",
    ),
    query(
        "09:12:01.702",
        CORE,
        "SELECT n.nspname, c.relname, c.relkind, c.reltuples FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname NOT IN ('pg_catalog', 'information_schema')",
        42,
    ),
    line(
        "09:12:01.760",
        ConsoleLevel::Info,
        CORE,
        "Schema loaded · 2 schemas, 8 tables, 3 views, 3 functions, 2 sequences",
    ),
    line(
        "09:12:02.010",
        ConsoleLevel::Info,
        WAREHOUSE,
        "Connecting to ch.warehouse.internal:8123 over HTTP as analyst",
    ),
    line(
        "09:12:02.188",
        ConsoleLevel::Info,
        WAREHOUSE,
        "Connected · ClickHouse 24.8.4.13 · timezone UTC · max_memory_usage 9.31 GiB",
    ),
    line(
        "09:12:02.301",
        ConsoleLevel::Info,
        BILLING,
        "Connected · MySQL 8.4.2 · sql_mode=STRICT_TRANS_TABLES,NO_ZERO_DATE · autocommit=1",
    ),
    line(
        "09:12:02.355",
        ConsoleLevel::Info,
        LAKE,
        "Opened ~/lake/events.duckdb · DuckDB v1.1.3 · 8 threads",
    ),
    line(
        "09:12:02.371",
        ConsoleLevel::Info,
        PLAYGROUND,
        "Opened ~/data/playground.db · SQLite 3.46.1 · journal_mode=wal",
    ),
    line(
        "09:12:02.402",
        ConsoleLevel::Info,
        CATALOG,
        "Connected · MongoDB 7.0.14 · replica set rs0 · primary mongo-1.dev.internal",
    ),
    line(
        "09:12:02.430",
        ConsoleLevel::Info,
        ERP,
        "Connecting to erp-sql01.corp:1433 as erp_reader (Encrypt=strict)",
    ),
    line(
        "09:12:02.912",
        ConsoleLevel::Debug,
        ERP,
        "PRELOGIN ok · TDS 8.0 · starting TLS handshake",
    ),
    line(
        "09:12:03.214",
        ConsoleLevel::Error,
        ERP,
        "TLS handshake failed: certificate signed by unknown authority (subject CN=erp-sql01.corp, issuer CN=CORP-ROOT-CA-2019)",
    ),
    line(
        "09:12:03.215",
        ConsoleLevel::Warning,
        ERP,
        "Retrying in 5 s (attempt 1 of 3)",
    ),
    line(
        "09:12:04.020",
        ConsoleLevel::Info,
        CACHE,
        "Resolving master mymaster via Sentinel redis-sentinel.prod.internal:26379",
    ),
    line(
        "09:12:04.388",
        ConsoleLevel::Warning,
        CACHE,
        "Sentinel reports master redis-a +sdown · failover in progress",
    ),
    line(
        "09:12:08.488",
        ConsoleLevel::Error,
        ERP,
        "TLS handshake failed: certificate signed by unknown authority (attempt 2 of 3)",
    ),
    line(
        "09:12:08.489",
        ConsoleLevel::Warning,
        ERP,
        "Retrying in 10 s (attempt 2 of 3)",
    ),
    line(
        "09:12:18.731",
        ConsoleLevel::Error,
        ERP,
        "TLS handshake failed: certificate signed by unknown authority (attempt 3 of 3)",
    ),
    line(
        "09:12:18.732",
        ConsoleLevel::Error,
        ERP,
        "Giving up · import CORP-ROOT-CA-2019 into the trust store or set TrustServerCertificate=yes",
    ),
    line(
        "09:12:30.000",
        ConsoleLevel::Debug,
        APP,
        "Pool Production · Core: 1 active, 3 idle, max 10",
    ),
    query(
        "09:14:22.031",
        CORE,
        "SELECT * FROM public.users ORDER BY created_at DESC LIMIT 500",
        38,
    ),
    line(
        "09:14:22.072",
        ConsoleLevel::Debug,
        CORE,
        "Fetched 500 rows · 10 columns · 182 KB",
    ),
    query(
        "09:15:40.517",
        CORE,
        "SELECT pln, count(*) FROM public.users GROUP BY 1",
        2,
    ),
    line(
        "09:15:40.519",
        ConsoleLevel::Error,
        CORE,
        "column \"pln\" does not exist · HINT: Perhaps you meant to reference the column \"users.plan\".",
    ),
    query(
        "09:16:03.880",
        CORE,
        "DROP TABLE IF EXISTS tmp_active_plans",
        1,
    ),
    line(
        "09:16:03.881",
        ConsoleLevel::Notice,
        CORE,
        "table \"tmp_active_plans\" does not exist, skipping",
    ),
    query(
        "09:16:04.002",
        CORE,
        "CREATE TEMP TABLE tmp_active_plans AS SELECT plan, count(*) AS users FROM public.users WHERE active GROUP BY plan",
        31,
    ),
    line("09:16:04.034", ConsoleLevel::Info, CORE, "SELECT 4"),
    query(
        "09:18:11.204",
        CORE,
        "WITH cohorts AS (…) SELECT to_char(c.cohort_month, 'YYYY-MM') AS cohort, c.plan, … GROUP BY 1, 2 ORDER BY cohort DESC, mrr DESC",
        64,
    ),
    line(
        "09:18:11.270",
        ConsoleLevel::Debug,
        CORE,
        "Fetched 48 rows · 6 columns · 4 KB",
    ),
    query(
        "09:19:50.110",
        CATALOG,
        "db.reviews.find({ rating: { $lte: 2 } }).sort({ created_at: -1 }).limit(20)",
        46,
    ),
    line(
        "09:20:05.112",
        ConsoleLevel::Info,
        CORE,
        "Refreshing schema for cryo_core",
    ),
    query(
        "09:20:05.170",
        CORE,
        "SELECT … FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace …",
        58,
    ),
    line(
        "09:20:05.171",
        ConsoleLevel::Info,
        CORE,
        "Schema refreshed · no changes",
    ),
    line(
        "09:21:47.630",
        ConsoleLevel::Notice,
        CORE,
        "autovacuum: VACUUM ANALYZE public.sessions · scanning heap 61% · 1.3M tuples (pg_stat_progress_vacuum)",
    ),
    query(
        "09:23:02.400",
        WAREHOUSE,
        "SELECT toStartOfMinute(ts) AS ts, event, user_id, path, duration_ms, country, session_id FROM analytics.events WHERE ts >= now() - INTERVAL 1 HOUR AND event IN ('page_view', 'signup', 'purchase') ORDER BY ts DESC LIMIT 50000",
        212,
    ),
    line(
        "09:23:02.468",
        ConsoleLevel::Info,
        WAREHOUSE,
        "Progress: 3.94 million rows, 94.21 MB (58.03 million rows/s., 1.39 GB/s.) · 34%",
    ),
    line(
        "09:23:02.541",
        ConsoleLevel::Info,
        WAREHOUSE,
        "Progress: 8.12 million rows, 195.60 MB (57.59 million rows/s., 1.39 GB/s.) · 71%",
    ),
    line(
        "09:23:02.612",
        ConsoleLevel::Info,
        WAREHOUSE,
        "50000 rows in set. Elapsed: 0.212 sec. Processed 11.47 million rows, 276.31 MB (54.10 million rows/s., 1.30 GB/s.) Peak memory usage: 312.40 MiB.",
    ),
    query(
        "09:24:30.900",
        BILLING,
        "SELECT a.id, a.owner, SUM(c.amount) AS charged FROM accounts a JOIN charges c ON c.account_id = a.id GROUP BY a.id, a.owner ORDER BY charged DESC LIMIT 500",
        54,
    ),
    line(
        "09:24:30.955",
        ConsoleLevel::Warning,
        BILLING,
        "1 warning · 1292 Truncated incorrect DOUBLE value: 'n/a'",
    ),
    query(
        "09:25:12.004",
        LAKE,
        "SELECT date_trunc('day', ts) AS day, count(*) AS events FROM raw_events GROUP BY ALL ORDER BY day",
        431,
    ),
    line(
        "09:25:12.436",
        ConsoleLevel::Debug,
        LAKE,
        "Scanned 48.2M rows · 1.1 GB read · 8 threads",
    ),
    query(
        "09:26:10.018",
        PLAYGROUND,
        "SELECT * FROM notes ORDER BY id DESC",
        1,
    ),
    line(
        "09:27:40.300",
        ConsoleLevel::Info,
        CORE,
        "Exporting public.orders to ~/Downloads/orders_2026-10-24.csv",
    ),
    query(
        "09:27:40.310",
        CORE,
        "COPY public.orders TO STDOUT WITH (FORMAT csv, HEADER)",
        2_904,
    ),
    line(
        "09:27:43.214",
        ConsoleLevel::Info,
        CORE,
        "Export finished · 184,302 rows · 21.4 MB in 2.9 s",
    ),
    query(
        "09:29:05.120",
        CORE,
        "SELECT o.user_id, sum(o.total) AS lifetime_value FROM public.orders AS o GROUP BY 1 ORDER BY 2 DESC",
        12_408,
    ),
    line(
        "09:29:17.528",
        ConsoleLevel::Warning,
        CORE,
        "canceling statement due to user request",
    ),
    query(
        "09:30:02.441",
        CORE,
        "UPDATE public.users SET plan = 'pro' WHERE id = 48210",
        3,
    ),
    line(
        "09:30:02.444",
        ConsoleLevel::Error,
        CORE,
        "cannot execute UPDATE in a read-only transaction (SQLSTATE 25006)",
    ),
    line(
        "09:31:12.002",
        ConsoleLevel::Info,
        ASSISTANT,
        "Run started · Claude Opus 5.5 · Production · Core · read-only tools",
    ),
    Seed {
        time: "09:31:14.110",
        level: ConsoleLevel::Info,
        source: ASSISTANT,
        message: "list_tables(schema: public) · 6 tables",
        duration_ms: Some(34),
    },
    Seed {
        time: "09:31:15.602",
        level: ConsoleLevel::Info,
        source: ASSISTANT,
        message: "describe_table(public.users) · 10 columns",
        duration_ms: Some(21),
    },
    Seed {
        time: "09:31:16.840",
        level: ConsoleLevel::Info,
        source: ASSISTANT,
        message: "describe_table(public.orders) · 8 columns",
        duration_ms: Some(19),
    },
    query(
        "09:32:12.300",
        CORE,
        "WITH last_paid AS (…) SELECT u.plan, CASE … END AS tenure, count(*) AS customers, … GROUP BY 1, 2 ORDER BY churn_pct DESC",
        1_842,
    ),
    line(
        "09:32:14.143",
        ConsoleLevel::Warning,
        CORE,
        "Slow query (1,842 ms) · Seq Scan on orders (184,302 rows) · consider an index on orders (user_id, placed_at)",
    ),
    line(
        "09:32:40.520",
        ConsoleLevel::Info,
        ASSISTANT,
        "Run finished · 4 tool calls · 8 rows returned",
    ),
    query(
        "09:34:18.221",
        CORE,
        "EXPLAIN (ANALYZE, BUFFERS) WITH last_paid AS (…) SELECT …",
        1_910,
    ),
    line(
        "09:34:20.150",
        ConsoleLevel::Debug,
        CORE,
        "Seq Scan on orders o (actual time=0.021..1601.338 rows=108412 loops=1) · Buffers: shared hit=212 read=3109",
    ),
    line(
        "09:34:24.880",
        ConsoleLevel::Warning,
        ASSISTANT,
        "create_index is waiting for approval · CREATE INDEX CONCURRENTLY idx_orders_user_paid_placed ON public.orders (user_id, placed_at DESC) WHERE status = 'paid'",
    ),
    line(
        "09:34:50.004",
        ConsoleLevel::Info,
        CATALOG,
        "Idle for 15 min · closing pool (3 sockets)",
    ),
    line("09:34:50.019", ConsoleLevel::Info, CATALOG, "Disconnected"),
    line(
        "09:35:40.402",
        ConsoleLevel::Warning,
        CACHE,
        "Reconnecting (attempt 7) · Sentinel has not elected a new master yet",
    ),
];

pub fn console_lines() -> Vec<ConsoleLine> {
    SEEDS
        .iter()
        .map(|seed| ConsoleLine {
            time: seed.time.into(),
            level: seed.level,
            source: seed.source.into(),
            message: seed.message.into(),
            duration_ms: seed.duration_ms,
        })
        .collect()
}
