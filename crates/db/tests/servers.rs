use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use db::{
    CancelToken, Client, ConnectParams, DbError, ExecuteOptions, GROUP_TABLES, GROUP_VIEWS,
    StatementOutcome,
};
use domain::{
    ColumnType, ConstraintKind, DriverKind, ObjectKind, ReferentialAction, ResultSet, SchemaObject,
    TableKind, TriggerTiming, Value,
};

const PG_URL: &str = "CRYO_TEST_PG_URL";
const MYSQL_URL: &str = "CRYO_TEST_MYSQL_URL";

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn suffix() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_micros())
        .unwrap_or_default();
    format!(
        "{}_{}",
        nanos % 1_000_000_000,
        COUNTER.fetch_add(1, Ordering::SeqCst)
    )
}

fn params(variable: &str) -> Option<ConnectParams> {
    let Ok(url) = std::env::var(variable) else {
        eprintln!("skipping: set {variable} to run this test against a live server");
        return None;
    };
    Some(ConnectParams::from_url(&url).expect("valid test url"))
}

async fn run_ok(client: &Client, sql: &str) -> Vec<StatementOutcome> {
    let outcomes = client
        .execute(sql, ExecuteOptions::default(), CancelToken::new())
        .await
        .expect("execute");
    assert!(
        outcomes.iter().all(StatementOutcome::is_ok),
        "{sql}\n{outcomes:#?}"
    );
    outcomes
}

fn first_rows(outcomes: &[StatementOutcome]) -> &db::QueryResult {
    outcomes
        .iter()
        .find_map(|outcome| outcome.rows())
        .map(AsRef::as_ref)
        .expect("rows")
}

fn find<'a>(objects: &'a [SchemaObject], name: &str) -> Option<&'a SchemaObject> {
    objects.iter().find(|object| &*object.name == name)
}

fn assert_cancel(outcomes: &[StatementOutcome], started: Instant) {
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(
        outcomes.last().and_then(|o| o.error()),
        Some(&DbError::Cancelled)
    );
}

async fn cancel_after(delay: Duration) -> CancelToken {
    let token = CancelToken::new();
    let trigger = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(delay).await;
        trigger.cancel();
    });
    token
}

#[test]
fn postgres_end_to_end() {
    let Some(params) = params(PG_URL) else {
        return;
    };
    runtime::block_on(async move {
        let client = Client::connect(params.clone()).await.expect("connect");
        let version = client.server_version().await.expect("version");
        assert!(matches!(
            version.product,
            DriverKind::Postgres | DriverKind::CockroachDb
        ));
        let schema = format!("cryo_it_{}", suffix());
        run_ok(
            &client,
            &format!(
                "CREATE SCHEMA {schema};
                 CREATE TABLE {schema}.users (id bigserial PRIMARY KEY, email text NOT NULL UNIQUE, plan text DEFAULT 'free');
                 COMMENT ON TABLE {schema}.users IS 'People';
                 COMMENT ON COLUMN {schema}.users.email IS 'Login';
                 CREATE TABLE {schema}.orders (
                    id bigserial PRIMARY KEY,
                    user_id bigint NOT NULL REFERENCES {schema}.users(id) ON DELETE CASCADE,
                    total numeric(10,2) NOT NULL CONSTRAINT total_positive CHECK (total >= 0),
                    placed_at timestamptz DEFAULT now());
                 CREATE INDEX idx_orders_user ON {schema}.orders (user_id);
                 CREATE FUNCTION {schema}.touch() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN NEW.placed_at := now(); RETURN NEW; END; $$;
                 CREATE TRIGGER trg_touch BEFORE INSERT OR UPDATE OF total ON {schema}.orders FOR EACH ROW EXECUTE FUNCTION {schema}.touch();
                 CREATE VIEW {schema}.big_orders AS SELECT * FROM {schema}.orders WHERE total > 50;
                 CREATE MATERIALIZED VIEW {schema}.totals AS SELECT user_id, sum(total) AS total FROM {schema}.orders GROUP BY 1;
                 INSERT INTO {schema}.users (email) VALUES ('ada@x.io'), ('grace@x.io');
                 INSERT INTO {schema}.orders (user_id, total) SELECT 1 + (g % 2), g FROM generate_series(1, 3000) g;
                 ANALYZE {schema}.orders;"
            ),
        )
        .await;

        let catalog = client.catalog(None).await.expect("catalog");
        let database = catalog
            .iter()
            .find(|object| !object.children.is_empty())
            .expect("current database is loaded");
        let ours = find(&database.children, &schema).expect("schema node");
        assert_eq!(ours.kind, ObjectKind::Schema);
        let tables = find(&ours.children, GROUP_TABLES).expect("tables");
        let orders = find(&tables.children, "orders").expect("orders");
        assert_eq!(orders.detail.as_deref(), Some("3k"));
        assert_eq!(orders.children[0].kind, ObjectKind::PrimaryKey);
        let views = find(&ours.children, GROUP_VIEWS).expect("views");
        assert_eq!(
            find(&views.children, "totals").map(|v| v.kind),
            Some(ObjectKind::MaterializedView)
        );
        assert!(find(&ours.children, db::GROUP_FUNCTIONS).is_some());
        assert!(find(&ours.children, db::GROUP_SEQUENCES).is_some());

        let structure = client
            .structure(&schema, "orders")
            .await
            .expect("structure");
        assert_eq!(structure.kind, TableKind::Table);
        assert_eq!(structure.stats.rows_estimate, 3000);
        assert!(structure.columns[0].primary_key);
        assert_eq!(structure.columns[2].data_type.as_ref(), "numeric(10,2)");
        assert_eq!(
            structure.foreign_keys[0].on_delete,
            ReferentialAction::Cascade
        );
        assert_eq!(
            structure.foreign_keys[0].references_table.as_ref(),
            format!("{schema}.users")
        );
        assert_eq!(
            structure.columns[1].foreign_key.as_ref().map(|r| &*r.table),
            Some("users")
        );
        assert!(
            structure
                .indexes
                .iter()
                .any(|i| &*i.name == "idx_orders_user" && !i.size.contains("n/a"))
        );
        assert!(
            structure
                .constraints
                .iter()
                .any(|c| c.kind == ConstraintKind::Check && &*c.name == "total_positive")
        );
        let trigger = &structure.triggers[0];
        assert_eq!(trigger.timing, TriggerTiming::Before);
        assert_eq!(
            trigger.events.iter().map(|e| &**e).collect::<Vec<_>>(),
            ["INSERT", "UPDATE OF total"]
        );
        assert_eq!(trigger.function.as_ref(), format!("{schema}.touch()"));
        assert!(
            structure
                .ddl
                .starts_with(&format!("CREATE TABLE {schema}.orders (")),
            "{}",
            structure.ddl
        );
        assert!(structure.ddl.contains("CREATE INDEX idx_orders_user"));
        assert!(structure.ddl.contains("CREATE TRIGGER trg_touch"));
        let users = client.structure(&schema, "users").await.expect("users");
        assert_eq!(users.comment.as_deref(), Some("People"));
        assert_eq!(users.columns[1].comment.as_deref(), Some("Login"));
        assert!(users.columns[1].unique);
        let view = client.structure(&schema, "big_orders").await.expect("view");
        assert!(view.ddl.starts_with("CREATE OR REPLACE VIEW"));

        let typed = run_ok(
            &client,
            "SELECT 1::int2 AS a, 2::int4 AS b, 3::int8 AS c, 1.5::float4 AS d, 2.25::float8 AS e, \
             12.30::numeric(10,2) AS f, true AS g, 'x'::text AS h, '2026-01-02 03:04:05'::timestamp AS i, \
             '2026-01-02'::date AS j, '{\"a\": 1}'::jsonb AS k, '00000000-0000-0000-0000-000000000001'::uuid AS l, \
             '1 day 02:00:00'::interval AS m, ARRAY[1, NULL, 3] AS n, '\\x0102'::bytea AS o, '10.0.0.1'::inet AS p, \
             NULL::text AS q, '2026-01-02 03:04:05+00'::timestamptz AS r",
        )
        .await;
        let result = first_rows(&typed);
        let expected = [
            Value::Int(1),
            Value::Int(2),
            Value::Int(3),
            Value::Float(1.5),
            Value::Float(2.25),
            Value::Text("12.30".into()),
            Value::Bool(true),
            Value::Text("x".into()),
            Value::Text("2026-01-02 03:04:05".into()),
            Value::Text("2026-01-02".into()),
            Value::Text("{\"a\": 1}".into()),
            Value::Text("00000000-0000-0000-0000-000000000001".into()),
            Value::Text("1 day 02:00:00".into()),
            Value::Text("{1,NULL,3}".into()),
            Value::Text("0x0102 (2 bytes)".into()),
            Value::Text("10.0.0.1".into()),
            Value::Null,
            Value::Text("2026-01-02 03:04:05+00".into()),
        ];
        for (index, value) in expected.into_iter().enumerate() {
            assert_eq!(
                result.value(0, index),
                value,
                "column {}",
                result.columns()[index].name
            );
        }
        assert_eq!(result.columns()[2].ty, ColumnType::BigInt);
        assert_eq!(result.columns()[10].ty, ColumnType::Json);

        let limited = client
            .execute(
                &format!("SELECT * FROM {schema}.orders ORDER BY id"),
                ExecuteOptions::default().with_row_limit(Some(10)),
                CancelToken::new(),
            )
            .await
            .expect("limited");
        assert!(first_rows(&limited).is_truncated());
        assert_eq!(first_rows(&limited).row_count(), 10);
        assert!(client.ping().await.is_ok());

        let error = client
            .execute(
                "SELECT 1;\nSELECT * FORM t",
                ExecuteOptions::default(),
                CancelToken::new(),
            )
            .await
            .expect("execute");
        let position = error[1].error().and_then(DbError::position);
        assert_eq!(position, Some("SELECT 1;\nSELECT * ".len()));

        let blocked = client
            .execute(
                &format!("DELETE FROM {schema}.orders; WITH d AS (DELETE FROM {schema}.orders RETURNING id) SELECT * FROM d"),
                ExecuteOptions { continue_on_error: true, ..ExecuteOptions::read_only() },
                CancelToken::new(),
            )
            .await
            .expect("read-only");
        assert_eq!(blocked[0].error(), Some(&DbError::ReadOnlyStatement));
        assert!(
            matches!(blocked[1].error(), Some(DbError::ReadOnlyRejected(_))),
            "{blocked:?}"
        );

        let mut read_only_params = params.clone();
        read_only_params.read_only = true;
        let reader = Client::connect(read_only_params)
            .await
            .expect("read-only connect");
        let bypass = reader
            .execute(
                &format!(
                    "SET default_transaction_read_only = off; SELECT count(*) FROM {schema}.orders"
                ),
                ExecuteOptions::default(),
                CancelToken::new(),
            )
            .await
            .expect("bypass attempt");
        assert_eq!(bypass[0].error(), Some(&DbError::ReadOnlyStatement));
        reader.close().await;

        let started = Instant::now();
        let cancelled = client
            .execute(
                "SELECT 1; SELECT pg_sleep(30)",
                ExecuteOptions::default(),
                cancel_after(Duration::from_millis(300)).await,
            )
            .await
            .expect("cancel");
        assert_cancel(&cancelled, started);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let sleeping = run_ok(
            &client,
            "SELECT count(*) FROM pg_stat_activity WHERE query = 'SELECT pg_sleep(30)' AND state = 'active'",
        )
        .await;
        assert_eq!(first_rows(&sleeping).value(0, 0), Value::Int(0));

        let session = client.session().await.expect("session");
        session
            .execute(
                &format!("BEGIN; DELETE FROM {schema}.orders"),
                ExecuteOptions::default(),
                CancelToken::new(),
            )
            .await
            .expect("begin");
        let inside = session
            .execute(
                &format!("SELECT count(*) FROM {schema}.orders"),
                ExecuteOptions::default(),
                CancelToken::new(),
            )
            .await
            .expect("inside");
        assert_eq!(first_rows(&inside).value(0, 0), Value::Int(0));
        session
            .execute("ROLLBACK", ExecuteOptions::default(), CancelToken::new())
            .await
            .expect("rollback");
        let outside = run_ok(&client, &format!("SELECT count(*) FROM {schema}.orders")).await;
        assert_eq!(first_rows(&outside).value(0, 0), Value::Int(3000));

        let plan = client
            .explain(&format!("SELECT * FROM {schema}.orders WHERE user_id = 1"))
            .await
            .expect("plan");
        assert!(plan.text.contains("orders"), "{}", plan.text);
        let columns = client
            .completion_columns(Some(&schema), "orders")
            .await
            .expect("columns");
        assert_eq!(columns.len(), 4);

        run_ok(&client, &format!("DROP SCHEMA {schema} CASCADE")).await;
        client.close().await;
    });
}

#[test]
fn mysql_end_to_end() {
    let Some(params) = params(MYSQL_URL) else {
        return;
    };
    runtime::block_on(async move {
        let client = Client::connect(params.clone()).await.expect("connect");
        let version = client.server_version().await.expect("version");
        assert!(matches!(
            version.product,
            DriverKind::MySql | DriverKind::MariaDb
        ));
        let database = client
            .default_database()
            .expect("url names a database")
            .to_owned();
        let tag = suffix();
        let users = format!("cryo_users_{tag}");
        let orders = format!("cryo_orders_{tag}");
        run_ok(
            &client,
            &format!(
                "CREATE TABLE {users} (id BIGINT AUTO_INCREMENT PRIMARY KEY, email VARCHAR(120) NOT NULL UNIQUE, active TINYINT(1) NOT NULL DEFAULT 1) COMMENT 'People';
                 CREATE TABLE {orders} (
                    id BIGINT AUTO_INCREMENT PRIMARY KEY,
                    user_id BIGINT NOT NULL,
                    total DECIMAL(10,2) NOT NULL,
                    note VARCHAR(20) DEFAULT 'none' COMMENT 'Free text',
                    CONSTRAINT {orders}_positive CHECK (total >= 0),
                    CONSTRAINT {orders}_user FOREIGN KEY (user_id) REFERENCES {users}(id) ON DELETE CASCADE,
                    INDEX idx_{orders}_user (user_id));
                 CREATE TRIGGER trg_{orders} BEFORE INSERT ON {orders} FOR EACH ROW SET NEW.note = 'ok';
                 CREATE VIEW v_{orders} AS SELECT id, total FROM {orders};
                 INSERT INTO {users} (email) VALUES ('ada@x.io'), ('grace@x.io');
                 INSERT INTO {orders} (user_id, total) VALUES (1, 10.50), (2, 99), (1, 0);"
            ),
        )
        .await;

        let catalog = client.catalog(None).await.expect("catalog");
        let node = find(&catalog, &database).expect("database node");
        let tables = find(&node.children, GROUP_TABLES).expect("tables");
        let table = find(&tables.children, &orders).expect("orders");
        assert_eq!(table.children[0].kind, ObjectKind::PrimaryKey);
        assert_eq!(table.children[2].detail.as_deref(), Some("decimal(10,2)"));
        let views = find(&node.children, GROUP_VIEWS).expect("views");
        assert!(find(&views.children, &format!("v_{orders}")).is_some());

        let structure = client
            .structure(&database, &orders)
            .await
            .expect("structure");
        assert!(structure.columns[0].primary_key);
        assert_eq!(
            structure.columns[0].default.as_deref(),
            Some("AUTO_INCREMENT")
        );
        assert_eq!(structure.columns[3].comment.as_deref(), Some("Free text"));
        assert_eq!(
            structure.columns[1]
                .foreign_key
                .as_ref()
                .map(|r| r.table.to_string()),
            Some(users.clone())
        );
        assert_eq!(
            structure.foreign_keys[0].on_delete,
            ReferentialAction::Cascade
        );
        assert!(structure.indexes.iter().any(|i| i.primary));
        assert!(
            structure
                .indexes
                .iter()
                .any(|i| *i.name == *format!("idx_{orders}_user"))
        );
        assert!(
            structure
                .constraints
                .iter()
                .any(|c| c.kind == ConstraintKind::Check)
        );
        assert_eq!(structure.triggers[0].timing, TriggerTiming::Before);
        assert!(
            structure.ddl.contains(&format!("CREATE TABLE `{orders}`")),
            "{}",
            structure.ddl
        );
        let user_structure = client.structure(&database, &users).await.expect("users");
        assert_eq!(user_structure.comment.as_deref(), Some("People"));
        assert!(user_structure.columns[1].unique);

        let typed = run_ok(
            &client,
            &format!(
                "SELECT id, email, active, CAST(1.5 AS DOUBLE) AS d, CAST(12.3 AS DECIMAL(10,2)) AS e, \
                 CAST('2026-01-02 03:04:05' AS DATETIME) AS f, CAST('2026-01-02' AS DATE) AS g, \
                 CAST('12:30:00' AS TIME) AS h, NULL AS i, CAST(18446744073709551615 AS UNSIGNED) AS j, \
                 X'00FF' AS k FROM {users} ORDER BY id"
            ),
        )
        .await;
        let result = first_rows(&typed);
        let expected = [
            Value::Int(1),
            Value::Text("ada@x.io".into()),
            Value::Bool(true),
            Value::Float(1.5),
            Value::Text("12.30".into()),
            Value::Text("2026-01-02 03:04:05".into()),
            Value::Text("2026-01-02".into()),
            Value::Text("12:30:00".into()),
            Value::Null,
            Value::Text("18446744073709551615".into()),
            Value::Text("0x00ff (2 bytes)".into()),
        ];
        for (index, value) in expected.into_iter().enumerate() {
            assert_eq!(
                result.value(0, index),
                value,
                "column {}",
                result.columns()[index].name
            );
        }

        let warned = client
            .execute(
                "SELECT CAST('abc' AS SIGNED)",
                ExecuteOptions::default(),
                CancelToken::new(),
            )
            .await
            .expect("warning");
        assert!(!warned[0].notices.is_empty(), "{warned:?}");

        let error = client
            .execute(
                "SELECT 1;\nSELECT * FORM t",
                ExecuteOptions::default(),
                CancelToken::new(),
            )
            .await
            .expect("execute");
        assert!(
            matches!(
                error[1].error(),
                Some(DbError::Syntax {
                    position: Some(_),
                    ..
                })
            ),
            "{error:?}"
        );

        let blocked = client
            .execute(
                &format!("DELETE FROM {orders}"),
                ExecuteOptions::read_only(),
                CancelToken::new(),
            )
            .await
            .expect("read-only");
        assert_eq!(blocked[0].error(), Some(&DbError::ReadOnlyStatement));
        let mut reader_params = params.clone();
        reader_params.read_only = true;
        let reader = Client::connect(reader_params).await.expect("reader");
        let rejected = reader
            .execute(
                &format!("SET SESSION TRANSACTION READ WRITE; SELECT * FROM {orders} FOR UPDATE"),
                ExecuteOptions {
                    continue_on_error: true,
                    ..ExecuteOptions::default()
                },
                CancelToken::new(),
            )
            .await
            .expect("reader");
        assert_eq!(rejected[0].error(), Some(&DbError::ReadOnlyStatement));
        reader.close().await;

        let limited = client
            .execute(
                &format!("SELECT * FROM {orders}"),
                ExecuteOptions::default().with_row_limit(Some(1)),
                CancelToken::new(),
            )
            .await
            .expect("limited");
        assert!(first_rows(&limited).is_truncated());
        assert!(client.ping().await.is_ok());

        let started = Instant::now();
        let cancelled = client
            .execute(
                "SELECT SLEEP(30)",
                ExecuteOptions::default(),
                cancel_after(Duration::from_millis(300)).await,
            )
            .await
            .expect("cancel");
        assert_cancel(&cancelled, started);

        let session = client.session().await.expect("session");
        session
            .execute(
                &format!("START TRANSACTION; DELETE FROM {orders}"),
                ExecuteOptions::default(),
                CancelToken::new(),
            )
            .await
            .expect("begin");
        session
            .execute("ROLLBACK", ExecuteOptions::default(), CancelToken::new())
            .await
            .expect("rollback");
        let count = run_ok(&client, &format!("SELECT COUNT(*) FROM {orders}")).await;
        assert_eq!(first_rows(&count).value(0, 0), Value::Int(3));

        let plan = client
            .explain(&format!("SELECT * FROM {orders} WHERE user_id = 1"))
            .await
            .expect("plan");
        assert!(!plan.text.is_empty());
        let columns = client
            .completion_columns(None, &orders)
            .await
            .expect("columns");
        assert_eq!(columns.len(), 4);

        run_ok(
            &client,
            &format!("DROP VIEW v_{orders}; DROP TABLE {orders}; DROP TABLE {users}"),
        )
        .await;
        client.close().await;
    });
}
