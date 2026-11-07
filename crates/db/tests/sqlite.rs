use std::{
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use db::{
    CancelToken, Client, ConnectParams, DbError, ExecuteOptions, GROUP_TABLES, GROUP_VIEWS, Output,
    StatementOutcome, create_sqlite_file,
};
use domain::{
    ColumnType, ConstraintKind, DriverKind, ObjectKind, ReferentialAction, ResultSet, SchemaObject,
    TableKind, TriggerTiming, Value,
};

const SCHEMA: &str = "
CREATE TABLE users (
    id INTEGER PRIMARY KEY,
    email TEXT NOT NULL UNIQUE,
    active BOOLEAN NOT NULL DEFAULT 1,
    score REAL,
    avatar BLOB
);
CREATE TABLE orders (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    total NUMERIC NOT NULL,
    note TEXT DEFAULT 'none',
    CONSTRAINT total_positive CHECK (total >= 0)
);
CREATE INDEX idx_orders_user ON orders (user_id);
CREATE TABLE audit (id INTEGER PRIMARY KEY, message TEXT);
CREATE TRIGGER trg_orders_audit AFTER INSERT ON orders
BEGIN
    INSERT INTO audit (message) VALUES ('order ' || NEW.id);
END;
CREATE VIEW active_users AS SELECT id, email FROM users WHERE active = 1;
INSERT INTO users (email, active, score, avatar) VALUES
    ('ada@example.com', 1, 9.5, X'00FF10'),
    ('linus@example.com', 0, NULL, NULL),
    ('grace@example.com', 1, 7.25, NULL);
INSERT INTO orders (user_id, total) VALUES (1, 10.5), (1, 99), (3, 0);
ANALYZE;
";

struct Fixture {
    dir: PathBuf,
    file: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn fixture() -> Fixture {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let dir = std::env::temp_dir().join(format!(
        "cryo-db-{}-{nanos}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    let file = dir.join("app.db");
    Fixture { dir, file }
}

async fn seeded(fixture: &Fixture) -> Client {
    create_sqlite_file(&fixture.file)
        .await
        .expect("create file");
    let client = Client::connect(ConnectParams::sqlite(&fixture.file))
        .await
        .expect("connect");
    let outcomes = client
        .execute(SCHEMA, ExecuteOptions::default(), CancelToken::new())
        .await
        .expect("seed");
    assert!(
        outcomes.iter().all(StatementOutcome::is_ok),
        "{outcomes:#?}"
    );
    client
}

fn run<F: std::future::Future>(future: F) -> F::Output {
    runtime::block_on(future)
}

fn find<'a>(objects: &'a [SchemaObject], name: &str) -> Option<&'a SchemaObject> {
    objects.iter().find(|object| &*object.name == name)
}

fn rows(outcome: &StatementOutcome) -> &db::QueryResult {
    outcome.rows().map(AsRef::as_ref).expect("row result")
}

#[test]
fn connects_and_reports_the_engine() {
    let fixture = fixture();
    run(async {
        let client = seeded(&fixture).await;
        let version = client.server_version().await.expect("version");
        assert_eq!(version.product, DriverKind::Sqlite);
        assert!(version.to_string().starts_with("SQLite 3."));
        assert!(client.ping().await.is_ok());
        assert_eq!(
            client.databases().await.expect("databases"),
            vec![std::sync::Arc::<str>::from("main")]
        );
        assert_eq!(client.default_schema(), "main");
        client.close().await;
        assert!(client.is_closed());
    });
}

#[test]
fn missing_files_are_reported_before_connecting() {
    let fixture = fixture();
    run(async {
        let error = Client::connect(ConnectParams::sqlite(&fixture.file))
            .await
            .expect_err("missing file");
        assert!(error.to_string().contains("could not be found"), "{error}");
        if !db::is_supported(DriverKind::Oracle) {
            let unsupported = Client::connect(ConnectParams::new(DriverKind::Oracle)).await;
            assert!(matches!(
                unsupported,
                Err(DbError::UnsupportedDriver(DriverKind::Oracle))
            ));
            assert!(
                unsupported
                    .err()
                    .is_some_and(|error| error.to_string().contains("--features oracle"))
            );
        }
    });
}

#[test]
fn catalog_matches_the_explorer_tree() {
    let fixture = fixture();
    run(async {
        let client = seeded(&fixture).await;
        let catalog = client.catalog(None).await.expect("catalog");
        assert_eq!(catalog.len(), 1);
        let main = &catalog[0];
        assert_eq!((main.kind, &*main.name), (ObjectKind::Database, "main"));
        let tables = find(&main.children, GROUP_TABLES).expect("tables group");
        assert_eq!(tables.kind, ObjectKind::Group);
        assert_eq!(tables.detail.as_deref(), Some("3"));
        let users = find(&tables.children, "users").expect("users");
        assert_eq!(users.kind, ObjectKind::Table);
        assert_eq!(users.detail.as_deref(), Some("3"));
        let columns: Vec<(&str, ObjectKind, Option<&str>)> = users
            .children
            .iter()
            .map(|column| (&*column.name, column.kind, column.detail.as_deref()))
            .collect();
        assert_eq!(
            columns,
            [
                ("id", ObjectKind::PrimaryKey, Some("INTEGER")),
                ("email", ObjectKind::Column, Some("TEXT")),
                ("active", ObjectKind::Column, Some("BOOLEAN")),
                ("score", ObjectKind::Column, Some("REAL")),
                ("avatar", ObjectKind::Column, Some("BLOB")),
            ]
        );
        let views = find(&main.children, GROUP_VIEWS).expect("views group");
        let active = find(&views.children, "active_users").expect("view");
        assert_eq!(active.kind, ObjectKind::View);
        assert_eq!(active.children.len(), 2);

        let again = client.catalog(None).await.expect("catalog again");
        assert_eq!(
            find(
                &find(&again[0].children, GROUP_TABLES)
                    .expect("tables")
                    .children,
                "users"
            )
            .map(|object| object.id),
            Some(users.id)
        );
    });
}

#[test]
fn structure_reads_keys_indexes_triggers_and_checks() {
    let fixture = fixture();
    run(async {
        let client = seeded(&fixture).await;
        let orders = client.structure("main", "orders").await.expect("structure");
        assert_eq!(orders.kind, TableKind::Table);
        assert_eq!(orders.stats.rows_estimate, 3);
        let names: Vec<&str> = orders.columns.iter().map(|c| &*c.name).collect();
        assert_eq!(names, ["id", "user_id", "total", "note"]);
        assert!(orders.columns[0].primary_key && !orders.columns[0].nullable);
        assert_eq!(orders.columns[3].default.as_deref(), Some("'none'"));
        let reference = orders.columns[1].foreign_key.as_ref().expect("fk ref");
        assert_eq!((&*reference.table, &*reference.column), ("users", "id"));
        let foreign = &orders.foreign_keys[0];
        assert_eq!(foreign.on_delete, ReferentialAction::Cascade);
        assert_eq!(&*foreign.references_table, "users");
        assert!(
            orders
                .indexes
                .iter()
                .any(|index| &*index.name == "idx_orders_user"
                    && index.columns.iter().map(|c| &**c).eq(["user_id"]))
        );
        assert!(orders.indexes.iter().any(|index| index.primary));
        let check = orders
            .constraints
            .iter()
            .find(|constraint| constraint.kind == ConstraintKind::Check)
            .expect("check");
        assert_eq!(&*check.name, "total_positive");
        assert_eq!(&*check.definition, "CHECK (total >= 0)");
        let trigger = &orders.triggers[0];
        assert_eq!(&*trigger.name, "trg_orders_audit");
        assert_eq!(trigger.timing, TriggerTiming::After);
        assert_eq!(
            trigger.events.iter().map(|e| &**e).collect::<Vec<_>>(),
            ["INSERT"]
        );
        assert!(trigger.function.contains("INSERT INTO audit"));
        assert!(orders.ddl.starts_with("CREATE TABLE orders ("));
        assert!(
            orders
                .ddl
                .contains("CREATE INDEX idx_orders_user ON orders (user_id);")
        );
        assert!(orders.ddl.contains("CREATE TRIGGER trg_orders_audit"));

        let users = client.structure("main", "users").await.expect("users");
        assert!(users.columns[1].unique);
        assert!(
            users
                .constraints
                .iter()
                .any(|constraint| constraint.kind == ConstraintKind::Unique
                    && &*constraint.definition == "UNIQUE (email)")
        );

        let view = client
            .structure("main", "active_users")
            .await
            .expect("view");
        assert_eq!(view.kind, TableKind::View);
        assert!(view.ddl.starts_with("CREATE VIEW active_users"));

        assert!(matches!(
            client.structure("main", "nope").await,
            Err(DbError::NotFound(_))
        ));
    });
}

#[test]
fn execute_returns_one_typed_outcome_per_statement() {
    let fixture = fixture();
    run(async {
        let client = seeded(&fixture).await;
        let script = "UPDATE users SET score = score + 1 WHERE score IS NOT NULL;\n\
                      SELECT id, email, active, score, avatar, NULL AS blank, 1.5 * 2 AS math FROM users ORDER BY id;\n\
                      SELECT * FROM users WHERE 0";
        let outcomes = client
            .execute(script, ExecuteOptions::default(), CancelToken::new())
            .await
            .expect("execute");
        assert_eq!(outcomes.len(), 3, "{outcomes:#?}");
        assert_eq!(outcomes[0].rows_affected(), Some(2));
        assert_eq!(&script[outcomes[1].span.clone()], &*outcomes[1].statement);

        let result = rows(&outcomes[1]);
        let types: Vec<ColumnType> = result.columns().iter().map(|c| c.ty).collect();
        assert_eq!(
            types,
            [
                ColumnType::BigInt,
                ColumnType::Text,
                ColumnType::Boolean,
                ColumnType::Decimal,
                ColumnType::Text,
                ColumnType::Text,
                ColumnType::Decimal,
            ]
        );
        assert_eq!(result.row_count(), 3);
        assert_eq!(result.value(0, 0), Value::Int(1));
        assert_eq!(result.value(0, 1), Value::Text("ada@example.com".into()));
        assert_eq!(result.value(0, 2), Value::Bool(true));
        assert_eq!(result.value(1, 2), Value::Bool(false));
        assert_eq!(result.value(0, 3), Value::Float(10.5));
        assert_eq!(result.value(1, 3), Value::Null);
        assert_eq!(result.value(0, 4), Value::Text("0x00ff10 (3 bytes)".into()));
        assert_eq!(result.value(0, 5), Value::Null);
        assert_eq!(result.value(0, 6), Value::Float(3.0));
        assert!(!result.is_truncated());

        let empty = rows(&outcomes[2]);
        assert_eq!(empty.row_count(), 0);
        assert_eq!(empty.columns().len(), 5);
        assert_eq!(&*empty.columns()[1].name, "email");
    });
}

#[test]
fn row_limits_bound_the_materialized_result() {
    let fixture = fixture();
    run(async {
        let client = seeded(&fixture).await;
        let outcomes = client
            .execute(
                "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 5000) SELECT x FROM n",
                ExecuteOptions::default().with_row_limit(Some(100)),
                CancelToken::new(),
            )
            .await
            .expect("execute");
        let result = rows(&outcomes[0]);
        assert_eq!(result.row_count(), 100);
        assert!(result.is_truncated());
        assert_eq!(result.value(99, 0), Value::Int(100));
        let after = client
            .execute(
                "SELECT count(*) FROM users",
                ExecuteOptions::default(),
                CancelToken::new(),
            )
            .await
            .expect("pool still healthy");
        assert_eq!(rows(&after[0]).value(0, 0), Value::Int(3));
    });
}

#[test]
fn errors_stop_the_script_unless_asked_to_continue() {
    let fixture = fixture();
    run(async {
        let client = seeded(&fixture).await;
        let script = "SELECT 1; SELEC 2; SELECT 3";
        let stopped = client
            .execute(script, ExecuteOptions::default(), CancelToken::new())
            .await
            .expect("execute");
        assert_eq!(stopped.len(), 2);
        assert!(matches!(stopped[1].error(), Some(DbError::Syntax { .. })));
        let continued = client
            .execute(
                script,
                ExecuteOptions {
                    continue_on_error: true,
                    ..ExecuteOptions::default()
                },
                CancelToken::new(),
            )
            .await
            .expect("execute");
        assert_eq!(continued.len(), 3);
        assert!(continued[2].is_ok());
        assert!(matches!(
            client
                .execute(
                    " -- nothing\n",
                    ExecuteOptions::default(),
                    CancelToken::new()
                )
                .await,
            Err(DbError::EmptyQuery)
        ));
    });
}

#[test]
fn read_only_execution_blocks_every_write() {
    let fixture = fixture();
    run(async {
        let client = seeded(&fixture).await;
        for statement in [
            "UPDATE users SET email = 'x'",
            "DELETE FROM users",
            "INSERT INTO users (email) VALUES ('x')",
            "CREATE TABLE extra (id INTEGER)",
            "DROP TABLE users",
            "PRAGMA query_only = OFF",
            "DELETE FROM orders RETURNING id",
            "WITH gone AS (SELECT 1) DELETE FROM orders RETURNING id",
        ] {
            let outcomes = client
                .execute(statement, ExecuteOptions::read_only(), CancelToken::new())
                .await
                .expect("execute");
            let error = outcomes[0].error().cloned();
            assert!(
                matches!(
                    error,
                    Some(
                        DbError::ReadOnlyStatement
                            | DbError::ReadOnlyBlocked { .. }
                            | DbError::ReadOnlyRejected(_)
                    )
                ),
                "{statement}: {error:?}"
            );
        }
        let count = client
            .execute(
                "SELECT count(*) FROM orders",
                ExecuteOptions::read_only(),
                CancelToken::new(),
            )
            .await
            .expect("select");
        assert_eq!(rows(&count[0]).value(0, 0), Value::Int(3));
        let write = client
            .execute(
                "DELETE FROM audit",
                ExecuteOptions::default(),
                CancelToken::new(),
            )
            .await
            .expect("writes allowed again");
        assert!(write[0].is_ok());
    });
}

#[test]
fn read_only_connections_open_the_file_read_only() {
    let fixture = fixture();
    run(async {
        seeded(&fixture).await.close().await;
        let mut params = ConnectParams::sqlite(&fixture.file);
        params.read_only = true;
        let client = Client::connect(params).await.expect("connect");
        assert!(client.is_read_only());
        let outcomes = client
            .execute(
                "SELECT count(*) FROM users; DELETE FROM users",
                ExecuteOptions::default(),
                CancelToken::new(),
            )
            .await
            .expect("execute");
        assert_eq!(rows(&outcomes[0]).value(0, 0), Value::Int(3));
        assert!(matches!(
            outcomes[1].error(),
            Some(DbError::ReadOnlyStatement)
        ));
    });
}

#[test]
fn cancellation_interrupts_a_running_statement() {
    let fixture = fixture();
    run(async {
        let client = seeded(&fixture).await;
        let cancel = CancelToken::new();
        let trigger = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            trigger.cancel();
        });
        let started = std::time::Instant::now();
        let outcomes = client
            .execute(
                "SELECT 1; WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 500000000) SELECT count(*) FROM n; SELECT 3",
                ExecuteOptions::default(),
                cancel,
            )
            .await
            .expect("execute");
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(outcomes.len(), 2);
        assert!(outcomes[0].is_ok());
        assert_eq!(outcomes[1].error(), Some(&DbError::Cancelled));
    });
}

#[test]
fn sessions_keep_transaction_state_between_calls() {
    let fixture = fixture();
    run(async {
        let client = seeded(&fixture).await;
        let session = client.session().await.expect("session");
        let options = ExecuteOptions::default;
        session
            .execute(
                "BEGIN; INSERT INTO users (email) VALUES ('tx@example.com'); CREATE TEMP TABLE scratch (x INTEGER)",
                options(),
                CancelToken::new(),
            )
            .await
            .expect("begin");
        let inside = session
            .execute(
                "SELECT count(*) FROM users; SELECT count(*) FROM scratch",
                options(),
                CancelToken::new(),
            )
            .await
            .expect("inside");
        assert_eq!(rows(&inside[0]).value(0, 0), Value::Int(4));
        assert!(inside[1].is_ok());
        session
            .execute("ROLLBACK", options(), CancelToken::new())
            .await
            .expect("rollback");
        let after = client
            .execute("SELECT count(*) FROM users", options(), CancelToken::new())
            .await
            .expect("after");
        assert_eq!(rows(&after[0]).value(0, 0), Value::Int(3));
    });
}

#[test]
fn explain_and_completion_columns() {
    let fixture = fixture();
    run(async {
        let client = seeded(&fixture).await;
        let plan = client
            .explain("SELECT * FROM orders INDEXED BY idx_orders_user WHERE user_id = 1")
            .await
            .expect("plan");
        assert!(plan.text.starts_with("QUERY PLAN\n"), "{}", plan.text);
        assert!(plan.text.contains("idx_orders_user"), "{}", plan.text);
        let columns = client
            .completion_columns(None, "orders")
            .await
            .expect("columns");
        assert_eq!(
            columns.iter().map(|c| &**c).collect::<Vec<_>>(),
            ["id", "user_id", "total", "note"]
        );
    });
}

#[test]
fn outputs_can_be_shared_as_domain_result_sets() {
    let fixture = fixture();
    run(async {
        let client = seeded(&fixture).await;
        let outcomes = client
            .execute(
                "SELECT email FROM users ORDER BY id",
                ExecuteOptions::default(),
                CancelToken::new(),
            )
            .await
            .expect("execute");
        let Ok(Output::Rows(result)) = &outcomes[0].output else {
            panic!("rows expected");
        };
        let shared: std::sync::Arc<dyn ResultSet> = result.shared();
        assert_eq!(shared.statement(), "SELECT email FROM users ORDER BY id");
        assert_eq!(shared.value(2, 0), Value::Text("grace@example.com".into()));
    });
}

#[test]
fn dropping_an_execution_discards_its_connection() {
    let fixture = fixture();
    run(async {
        let client = seeded(&fixture).await;
        let abandoned = tokio::time::timeout(
            Duration::from_millis(100),
            client.execute(
                "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 500000000) SELECT count(*) FROM n",
                ExecuteOptions::default(),
                CancelToken::new(),
            ),
        )
        .await;
        assert!(abandoned.is_err());
        for _ in 0..4 {
            let outcomes = tokio::time::timeout(
                Duration::from_secs(5),
                client.execute("SELECT 1", ExecuteOptions::default(), CancelToken::new()),
            )
            .await
            .expect("pool keeps serving")
            .expect("execute");
            assert_eq!(rows(&outcomes[0]).value(0, 0), Value::Int(1));
        }
    });
}

#[test]
fn client_futures_can_run_on_the_shared_runtime() {
    fn send<T: Send + 'static>(future: T) -> T {
        future
    }
    let fixture = fixture();
    let file = fixture.file.clone();
    let receiver = runtime::spawn_result(send(async move {
        create_sqlite_file(&file).await.expect("file");
        let client = Client::connect(ConnectParams::sqlite(&file))
            .await
            .expect("connect");
        let catalog = client.catalog(None).await.map(|tree| tree.len());
        let session = client.session().await.expect("session");
        let executed = session
            .execute("SELECT 1", ExecuteOptions::default(), CancelToken::new())
            .await
            .map(|outcomes| outcomes.len());
        let plan = client
            .explain("SELECT 1")
            .await
            .map(|plan| !plan.text.is_empty());
        let structure = client.structure("", "missing").await.is_err();
        (catalog, executed, plan, structure)
    }));
    let outcome = futures::executor::block_on(receiver).expect("task finished");
    assert_eq!(outcome, (Ok(1), Ok(1), Ok(true), true));
}

async fn count_users(client: &Client) -> Value {
    let outcomes = client
        .execute(
            "SELECT count(*) FROM users",
            ExecuteOptions::default(),
            CancelToken::new(),
        )
        .await
        .expect("count");
    rows(&outcomes[0]).value(0, 0)
}

#[test]
fn session_transactions_commit_and_roll_back() {
    let fixture = fixture();
    run(async {
        let client = seeded(&fixture).await;
        assert!(db::supports_transactions(DriverKind::Sqlite));
        assert_eq!(db::begin_statement(DriverKind::Sqlite), Some("BEGIN"));
        let session = client.session().await.expect("session");
        let insert = |email: &'static str| {
            let session = session.clone();
            async move {
                let outcomes = session
                    .execute(
                        &format!("INSERT INTO users (email) VALUES ('{email}')"),
                        ExecuteOptions::default(),
                        CancelToken::new(),
                    )
                    .await
                    .expect("insert");
                assert!(
                    outcomes.iter().all(StatementOutcome::is_ok),
                    "{outcomes:#?}"
                );
            }
        };

        session.begin().await.expect("begin");
        insert("rolled@example.com").await;
        session.rollback().await.expect("rollback");
        assert_eq!(count_users(&client).await, Value::Int(3));

        session.begin().await.expect("begin again");
        insert("kept@example.com").await;
        session.commit().await.expect("commit");
        assert_eq!(count_users(&client).await, Value::Int(4));
        assert!(session.is_attached().await);

        session.begin().await.expect("third begin");
        insert("released@example.com").await;
        session.release().await;
        assert!(!session.is_attached().await);
        assert_eq!(count_users(&client).await, Value::Int(4));
    });
}

#[test]
fn committing_a_detached_session_fails_and_rollback_is_a_no_op() {
    let fixture = fixture();
    run(async {
        let client = seeded(&fixture).await;
        let session = client.session().await.expect("session");
        session.reset().await;
        assert!(matches!(session.commit().await, Err(DbError::Closed)));
        assert_eq!(session.rollback().await, Ok(()));
    });
}

#[test]
fn begin_failures_are_reported() {
    let fixture = fixture();
    run(async {
        let client = seeded(&fixture).await;
        let session = client.session().await.expect("session");
        session.begin().await.expect("begin");
        assert!(session.begin().await.is_err());
        session.rollback().await.expect("rollback");
    });
}

#[test]
fn startup_sql_runs_on_every_pooled_connection() {
    let fixture = fixture();
    run(async {
        seeded(&fixture).await.close().await;
        let mut params = ConnectParams::sqlite(&fixture.file);
        params.startup_sql = Some(String::from(
            "CREATE TEMP TABLE boot (x);\nINSERT INTO boot VALUES (7);",
        ));
        let client = Client::connect(params).await.expect("connect");
        let outcomes = client
            .execute(
                "SELECT x FROM boot",
                ExecuteOptions::default(),
                CancelToken::new(),
            )
            .await
            .expect("execute");
        assert_eq!(rows(&outcomes[0]).rows().len(), 1);
        client.close().await;

        let mut broken = ConnectParams::sqlite(&fixture.file);
        broken.startup_sql = Some(String::from("SELECT * FROM missing_table"));
        assert!(Client::connect(broken).await.is_err());
    });
}

#[test]
fn schema_changes_are_seen_by_every_pooled_connection() {
    let fixture = fixture();
    run(async {
        let client = seeded(&fixture).await;
        let warm = (0..6).map(|_| {
            client.execute(
                "SELECT id, email FROM users",
                ExecuteOptions::default(),
                CancelToken::new(),
            )
        });
        for outcomes in futures::future::join_all(warm).await {
            assert!(outcomes.expect("warm").iter().all(StatementOutcome::is_ok));
        }
        for round in 0..5 {
            let column = format!("extra_{round}");
            let alter = client
                .execute(
                    &format!("ALTER TABLE users ADD COLUMN {column} TEXT"),
                    ExecuteOptions::default(),
                    CancelToken::new(),
                )
                .await
                .expect("alter");
            assert!(alter.iter().all(StatementOutcome::is_ok), "{alter:#?}");
            let select = format!("SELECT {column} FROM users");
            let reads = (0..6)
                .map(|_| client.execute(&select, ExecuteOptions::default(), CancelToken::new()));
            for outcomes in futures::future::join_all(reads).await {
                let outcomes = outcomes.expect("read");
                assert!(
                    outcomes.iter().all(StatementOutcome::is_ok),
                    "round {round}: {outcomes:#?}"
                );
            }
        }
        client.close().await;
    });
}

#[test]
fn ddl_sequences_run_statement_by_statement_on_the_pool() {
    let fixture = fixture();
    run(async {
        create_sqlite_file(&fixture.file)
            .await
            .expect("create file");
        let client = Client::connect(ConnectParams::sqlite(&fixture.file))
            .await
            .expect("connect");
        let statements = [
            "CREATE TABLE invoices (id integer NOT NULL PRIMARY KEY)",
            "ALTER TABLE invoices ADD COLUMN amount numeric(10,2)",
            "ALTER TABLE invoices RENAME COLUMN amount TO total",
            "ALTER TABLE invoices RENAME TO bills",
            "ALTER TABLE bills DROP COLUMN total",
            "SELECT id FROM bills",
        ];
        for statement in statements {
            let outcomes = client
                .execute(statement, ExecuteOptions::default(), CancelToken::new())
                .await
                .expect("execute");
            assert!(
                outcomes.iter().all(StatementOutcome::is_ok),
                "{statement}: {outcomes:#?}"
            );
        }
        client.close().await;
    });
}
