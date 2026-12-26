use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use db::{
    CancelToken, Client, ConnectParams, DbError, ExecuteOptions, QueryResult, StatementOutcome,
};
use domain::{ColumnType, ObjectKind, ResultSet, SchemaObject, Value};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn suffix() -> String {
    let micros = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_micros())
        .unwrap_or_default();
    format!(
        "{}_{}",
        micros % 1_000_000_000,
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

async fn run(client: &Client, script: &str) -> Vec<StatementOutcome> {
    client
        .execute(script, ExecuteOptions::default(), CancelToken::new())
        .await
        .expect("execute")
}

async fn run_ok(client: &Client, script: &str) -> Vec<StatementOutcome> {
    let outcomes = run(client, script).await;
    assert!(
        outcomes.iter().all(StatementOutcome::is_ok),
        "{script}\n{outcomes:#?}"
    );
    outcomes
}

fn rows(outcome: &StatementOutcome) -> &QueryResult {
    outcome.rows().map(AsRef::as_ref).expect("rows")
}

fn find<'a>(objects: &'a [SchemaObject], name: &str) -> Option<&'a SchemaObject> {
    objects.iter().find_map(|object| {
        if &*object.name == name {
            Some(object)
        } else {
            find(&object.children, name)
        }
    })
}

fn text(value: &str) -> Value {
    Value::Text(value.to_owned().into())
}

#[cfg(feature = "duckdb")]
#[test]
fn duckdb_files_run_queries_catalog_and_structure() {
    let dir = std::env::temp_dir().join(format!("cryo_duck_{}", suffix()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let file = dir.join("lake.duckdb");
    runtime::block_on(async {
        let client = Client::connect(ConnectParams::duckdb(&file))
            .await
            .expect("connect");
        assert!(db::is_supported(domain::DriverKind::DuckDb));
        assert!(
            client
                .server_version()
                .await
                .expect("version")
                .to_string()
                .starts_with("DuckDB ")
        );
        assert_eq!(client.default_schema(), "main");
        let outcomes = run_ok(
            &client,
            "CREATE TABLE users (id INTEGER PRIMARY KEY, email VARCHAR UNIQUE NOT NULL, score DOUBLE, born DATE, tags VARCHAR[], meta JSON, uid UUID DEFAULT uuid());\n\
             CREATE TABLE orders (id BIGINT PRIMARY KEY, user_id INTEGER REFERENCES users(id), total DECIMAL(10,2) CHECK (total >= 0));\n\
             CREATE INDEX orders_user ON orders(user_id);\n\
             CREATE VIEW rich AS SELECT * FROM users WHERE score > 10;\n\
             INSERT INTO users (id, email, score, born, tags, meta) VALUES (1, 'ada@x', 12.5, DATE '1815-12-10', ['math'], '{\"a\": 1}'), (2, 'linus@x', 3, NULL, [], NULL);\n\
             INSERT INTO orders VALUES (10, 1, 9.99), (11, 1, 20.00);\n\
             SELECT users.id, email, score, born, tags, meta, total FROM users LEFT JOIN orders ON orders.user_id = users.id ORDER BY users.id, orders.id;\n\
             FROM users SELECT count(*) AS n",
        )
        .await;
        assert_eq!(outcomes[4].rows_affected(), Some(2));
        let joined = rows(&outcomes[6]);
        assert_eq!(joined.row_count(), 3);
        assert_eq!(joined.value(0, 0), Value::Int(1));
        assert_eq!(joined.value(0, 1), text("ada@x"));
        assert_eq!(joined.value(0, 2), Value::Float(12.5));
        assert_eq!(joined.value(0, 3), text("1815-12-10"));
        assert_eq!(joined.columns()[3].ty, ColumnType::Timestamp);
        assert_eq!(joined.columns()[4].ty, ColumnType::Json);
        assert_eq!(&*joined.source_types()[5], "JSON");
        assert_eq!(&*joined.source_types()[6], "DECIMAL(10,2)");
        assert_eq!(joined.value(0, 6), text("9.99"));
        assert_eq!(joined.value(2, 3), Value::Null);
        assert_eq!(rows(&outcomes[7]).value(0, 0), Value::Int(2));

        let stolen = dir.join("stolen.csv");
        for sql in [
            String::from("SELECT 1 /* /* */ ' */; COMMIT; DROP TABLE orders; --'"),
            String::from(r"SELECT '\'; COMMIT; DROP TABLE orders; --'"),
            String::from("SELECT 1 AS a$$; COMMIT; DROP TABLE orders; --$$"),
            format!("EXPLAIN ANALYZE COPY(SELECT 1) TO '{}'", stolen.display()),
            format!(
                "EXPLAIN (ANALYZE) COPY\n(SELECT 1) TO '{}'",
                stolen.display()
            ),
            format!(
                "EXPLAIN /* /* */ SELECT */ COPY(SELECT 1) TO '{}'",
                stolen.display()
            ),
            format!(
                "EXPLAIN (ANALYZE /*)select*/) COPY(SELECT 1) TO '{}'",
                stolen.display()
            ),
            format!(
                "--\rCOPY(SELECT 1) TO '{}' /*\nSELECT 1 */",
                stolen.display()
            ),
        ] {
            let result = client
                .execute(&sql, ExecuteOptions::read_only(), CancelToken::new())
                .await;
            assert!(
                result.is_err()
                    || result
                        .unwrap()
                        .iter()
                        .any(|outcome| outcome.error().is_some()),
                "{sql}"
            );
            let _ = client.explain(&sql).await;
            assert!(!stolen.exists(), "{sql}");
        }
        assert_eq!(
            rows(&run_ok(&client, "SELECT count(*) FROM orders").await[0]).value(0, 0),
            Value::Int(2)
        );
        for sql in [
            "SELECT 'a;b' AS t",
            "EXPLAIN ANALYZE SELECT count(*) FROM users",
            "EXPLAIN (FORMAT json) SELECT 1",
            "PIVOT users ON id USING count(*)",
            "FROM users",
            "SELECT 'data/*/*.parquet'",
            "DESCRIBE users",
            "SUMMARIZE users",
        ] {
            let result = client
                .execute(sql, ExecuteOptions::read_only(), CancelToken::new())
                .await
                .expect(sql);
            assert!(result[0].error().is_none(), "{sql}: {result:?}");
        }

        let limited = client
            .execute(
                "SELECT * FROM range(100000)",
                ExecuteOptions::default().with_row_limit(Some(10)),
                CancelToken::new(),
            )
            .await
            .expect("limited");
        assert_eq!(rows(&limited[0]).row_count(), 10);
        assert!(rows(&limited[0]).is_truncated());

        let blocked = client
            .execute(
                "SELECT 1; DELETE FROM users",
                ExecuteOptions::read_only(),
                CancelToken::new(),
            )
            .await
            .expect("read only");
        assert!(blocked[0].is_ok());
        assert_eq!(blocked[1].error(), Some(&DbError::ReadOnlyStatement));
        let error = run(&client, "SELEC 1").await;
        assert!(
            matches!(error[0].error(), Some(DbError::Syntax { .. })),
            "{error:?}"
        );

        let catalog = client.catalog(None).await.expect("catalog");
        let lake = find(&catalog, "lake").expect("database");
        assert_eq!(lake.kind, ObjectKind::Database);
        let main = find(&lake.children, "main").expect("schema");
        let users = find(&main.children, "users").expect("users");
        assert_eq!(users.kind, ObjectKind::Table);
        assert_eq!(users.children[0].kind, ObjectKind::PrimaryKey);
        assert!(find(&main.children, "rich").is_some_and(|view| view.kind == ObjectKind::View));

        let structure = client.structure("main", "orders").await.expect("structure");
        assert_eq!(structure.columns.len(), 3);
        assert!(structure.columns[0].primary_key);
        assert_eq!(structure.foreign_keys.len(), 1);
        assert_eq!(&*structure.foreign_keys[0].references_table, "users");
        assert!(structure.columns[1].foreign_key.is_some());
        assert!(
            structure
                .constraints
                .iter()
                .any(|constraint| constraint.definition.contains("total"))
        );
        assert!(
            structure
                .indexes
                .iter()
                .any(|index| &*index.name == "orders_user")
        );
        assert!(structure.ddl.contains("CREATE TABLE"), "{}", structure.ddl);
        let users = client
            .structure("", "users")
            .await
            .expect("users structure");
        assert!(
            users
                .columns
                .iter()
                .any(|column| &*column.name == "email" && column.unique && !column.nullable)
        );
        assert!(matches!(
            client.structure("main", "missing").await,
            Err(DbError::NotFound(_))
        ));
        assert_eq!(
            client
                .completion_columns(None, "orders")
                .await
                .expect("columns")
                .len(),
            3
        );

        let plan = client
            .explain("SELECT * FROM orders WHERE user_id = 1")
            .await
            .expect("plan");
        assert!(!plan.text.is_empty());

        let session = client.session().await.expect("session");
        session
            .execute(
                "CREATE TEMP TABLE scratch AS SELECT 42 AS answer",
                ExecuteOptions::default(),
                CancelToken::new(),
            )
            .await
            .expect("temp");
        let answer = session
            .execute(
                "SELECT answer FROM scratch",
                ExecuteOptions::default(),
                CancelToken::new(),
            )
            .await
            .expect("answer");
        assert_eq!(rows(&answer[0]).value(0, 0), Value::Int(42));

        let cancel = CancelToken::new();
        let trigger = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            trigger.cancel();
        });
        let started = Instant::now();
        let slow = client
            .execute(
                "SELECT count(*) FROM range(100000000000) a",
                ExecuteOptions::default(),
                cancel,
            )
            .await
            .expect("cancel run");
        assert_eq!(slow[0].error(), Some(&DbError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(10));
        client.close().await;
    });
    runtime::block_on(async {
        let mut params = ConnectParams::duckdb(&file);
        params.read_only = true;
        let client = Client::connect(params).await.expect("read-only connect");
        let rejected = run(&client, "INSERT INTO users (id, email) VALUES (9, 'x')").await;
        assert!(rejected[0].error().is_some(), "{rejected:?}");
        let memory = Client::connect(ConnectParams::new(domain::DriverKind::DuckDb))
            .await
            .expect("memory");
        assert_eq!(memory.endpoint(), ":memory:");
        assert_eq!(
            rows(&run_ok(&memory, "SELECT 40 + 2 AS n").await[0]).value(0, 0),
            Value::Int(42)
        );
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "needs CRYO_TEST_REDIS_URL"]
fn redis_commands_catalog_and_structure() {
    let Some(params) = params("CRYO_TEST_REDIS_URL") else {
        return;
    };
    runtime::block_on(async {
        let client = Client::connect(params).await.expect("connect");
        assert!(client.ping().await.is_ok());
        let version = client.server_version().await.expect("version");
        assert!(version.to_string().starts_with("Redis "), "{version}");
        let tag = suffix();
        let script = format!(
            "SET cryo:{tag}:greeting \"hello world\"\nHSET cryo:{tag}:user name Ada age 36\nRPUSH cryo:{tag}:queue a b c\nZADD cryo:{tag}:board 1.5 x 3 y\nGET cryo:{tag}:greeting\nHGETALL cryo:{tag}:user\nZRANGE cryo:{tag}:board 0 -1 WITHSCORES\nLRANGE cryo:{tag}:queue 0 -1"
        );
        let outcomes = run_ok(&client, &script).await;
        assert_eq!(outcomes.len(), 8);
        assert_eq!(rows(&outcomes[4]).value(0, 0), text("hello world"));
        let hash = rows(&outcomes[5]);
        assert_eq!(&*hash.columns()[0].name, "field");
        assert_eq!(hash.row_count(), 2);
        let board = rows(&outcomes[6]);
        assert_eq!(board.value(1, 1), Value::Float(3.0));
        assert_eq!(board.columns()[1].ty, ColumnType::Decimal);
        let queue = rows(&outcomes[7]);
        assert_eq!(queue.row_count(), 3);

        let limited = client
            .execute(
                &format!("LRANGE cryo:{tag}:queue 0 -1"),
                ExecuteOptions::default().with_row_limit(Some(2)),
                CancelToken::new(),
            )
            .await
            .expect("limited");
        assert!(rows(&limited[0]).is_truncated());

        let blocked = client
            .execute(
                &format!("GET cryo:{tag}:greeting\nDEL cryo:{tag}:greeting"),
                ExecuteOptions::read_only(),
                CancelToken::new(),
            )
            .await
            .expect("read only run");
        assert!(blocked[0].is_ok());
        assert_eq!(blocked[1].error(), Some(&DbError::ReadOnlyStatement));

        let error = run(&client, "HGETALL").await;
        assert!(
            matches!(error[0].error(), Some(DbError::Server { .. })),
            "{error:?}"
        );
        let bad_quote = client
            .execute(
                "SET a \"open",
                ExecuteOptions::default(),
                CancelToken::new(),
            )
            .await;
        assert!(matches!(bad_quote, Err(DbError::Syntax { .. })));

        let catalog = client.catalog(None).await.expect("catalog");
        let db0 = find(&catalog, "db0").expect("db0");
        assert_eq!(db0.kind, ObjectKind::Database);
        let pattern = find(&db0.children, "cryo:*").expect("cryo pattern");
        assert_eq!(pattern.kind, ObjectKind::Key);
        assert!(
            find(&pattern.children, &format!("cryo:{tag}:user"))
                .is_some_and(|key| key.detail.as_deref() == Some("hash"))
        );

        let structure = client
            .structure("db0", &format!("cryo:{tag}:user"))
            .await
            .expect("structure");
        let fields: Vec<&str> = structure
            .columns
            .iter()
            .map(|column| &*column.name)
            .collect();
        assert!(
            fields.contains(&"name") && fields.contains(&"age"),
            "{fields:?}"
        );
        assert_eq!(structure.stats.rows_estimate, 2);
        assert!(structure.ddl.contains("HSET"), "{}", structure.ddl);
        assert!(
            structure
                .comment
                .as_deref()
                .is_some_and(|comment| comment.starts_with("hash"))
        );
        assert!(matches!(
            client.structure("db0", "cryo:missing:key").await,
            Err(DbError::NotFound(_))
        ));
        let completion = client
            .completion_columns(Some("db0"), &format!("cryo:{tag}:user"))
            .await
            .expect("completion");
        assert_eq!(completion.len(), 2);

        let session = client.session().await.expect("session");
        let selected = session
            .execute(
                &format!("SELECT 1\nSET cryo:{tag}:in1 yes\nSELECT 0\nEXISTS cryo:{tag}:in1"),
                ExecuteOptions::default(),
                CancelToken::new(),
            )
            .await
            .expect("session run");
        assert!(
            selected.iter().all(StatementOutcome::is_ok),
            "{selected:#?}"
        );
        assert_eq!(rows(&selected[3]).value(0, 0), Value::Int(0));
        let other_db = client
            .execute(
                &format!("GET cryo:{tag}:in1"),
                ExecuteOptions {
                    database: Some(String::from("1")),
                    ..ExecuteOptions::default()
                },
                CancelToken::new(),
            )
            .await
            .expect("db1 read");
        assert_eq!(rows(&other_db[0]).value(0, 0), text("yes"));

        let cancel = CancelToken::new();
        let waiter = cancel.clone();
        let started = Instant::now();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            waiter.cancel();
        });
        let blocked = session
            .execute(
                &format!("BLPOP cryo:{tag}:never 30"),
                ExecuteOptions::default(),
                cancel,
            )
            .await
            .expect("cancel run");
        assert_eq!(blocked[0].error(), Some(&DbError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(5));

        run_ok(
            &client,
            &format!("DEL cryo:{tag}:greeting cryo:{tag}:user cryo:{tag}:queue cryo:{tag}:board"),
        )
        .await;
        client
            .execute(
                &format!("DEL cryo:{tag}:in1"),
                ExecuteOptions {
                    database: Some(String::from("db1")),
                    ..ExecuteOptions::default()
                },
                CancelToken::new(),
            )
            .await
            .expect("cleanup");
        client.close().await;
        assert!(client.is_closed());
    });
}

#[test]
#[ignore = "needs CRYO_TEST_MONGO_URL"]
fn mongo_shell_catalog_and_structure() {
    let Some(params) = params("CRYO_TEST_MONGO_URL") else {
        return;
    };
    runtime::block_on(async {
        let client = Client::connect(params).await.expect("connect");
        assert!(
            client
                .server_version()
                .await
                .expect("version")
                .to_string()
                .starts_with("MongoDB ")
        );
        let database = format!("cryo_{}", suffix());
        let options = ExecuteOptions {
            database: Some(database.clone()),
            ..ExecuteOptions::default()
        };
        let script = "db.people.insertMany([{ name: 'Ada', age: 36, tags: ['math'], joined: ISODate('2024-01-02T03:04:05Z') }, { name: 'Linus', age: NumberLong(54), address: { city: 'Portland' } }, { name: 'Grace', age: 85 }]);\n\
            db.people.createIndex({ name: 1 }, { unique: true })\n\
            db.people.find({ age: { $gt: 40 } }, { _id: 0 }).sort({ age: -1 })\n\
            db.people.countDocuments({})\n\
            db.people.aggregate([{ $group: { _id: null, total: { $sum: '$age' } } }])\n\
            db.people.updateOne({ name: 'Ada' }, { $set: { age: 37 } })\n\
            db.people.distinct('name')";
        let outcomes = client
            .execute(script, options.clone(), CancelToken::new())
            .await
            .expect("run");
        assert!(
            outcomes.iter().all(StatementOutcome::is_ok),
            "{outcomes:#?}"
        );
        assert_eq!(outcomes[0].rows_affected(), Some(3));
        let found = rows(&outcomes[2]);
        let names: Vec<&str> = found.columns().iter().map(|column| &*column.name).collect();
        assert_eq!(names, ["name", "age", "address"]);
        assert_eq!(found.value(0, 2), Value::Null);
        assert_eq!(found.value(0, 0), text("Grace"));
        assert_eq!(found.columns()[1].ty, ColumnType::BigInt);
        assert_eq!(rows(&outcomes[3]).value(0, 0), Value::Int(3));
        assert_eq!(rows(&outcomes[4]).value(0, 1), Value::Int(36 + 54 + 85));
        assert_eq!(outcomes[5].rows_affected(), Some(1));
        assert_eq!(rows(&outcomes[6]).row_count(), 3);

        let limited = client
            .execute(
                "db.people.find()",
                options.clone().with_row_limit(Some(2)),
                CancelToken::new(),
            )
            .await
            .expect("limited");
        assert!(rows(&limited[0]).is_truncated());
        assert_eq!(rows(&limited[0]).row_count(), 2);

        let read_only = ExecuteOptions {
            read_only: true,
            ..options.clone()
        };
        let blocked = client
            .execute("db.people.find({})\ndb.people.deleteMany({})\ndb.people.aggregate([{ $out: 'copy' }])", read_only, CancelToken::new())
            .await
            .expect("read only run");
        assert!(blocked[0].is_ok());
        assert_eq!(blocked[1].error(), Some(&DbError::ReadOnlyStatement));

        let syntax = client
            .execute(
                "db.people.find({ age: })",
                options.clone(),
                CancelToken::new(),
            )
            .await
            .expect("syntax run");
        assert!(matches!(syntax[0].error(), Some(DbError::Syntax { .. })));

        let catalog = client.catalog(Some(&database)).await.expect("catalog");
        let node = find(&catalog, &database).expect("database node");
        let people = find(&node.children, "people").expect("collection");
        assert_eq!(people.kind, ObjectKind::Collection);
        assert!(
            people
                .children
                .iter()
                .any(|field| &*field.name == "_id" && field.kind == ObjectKind::PrimaryKey)
        );

        let structure = client
            .structure(&database, "people")
            .await
            .expect("structure");
        assert!(
            structure
                .columns
                .iter()
                .any(|column| &*column.name == "name" && column.unique)
        );
        assert!(
            structure
                .indexes
                .iter()
                .any(|index| index.unique && index.columns.iter().any(|c| &**c == "name"))
        );
        assert_eq!(structure.stats.rows_estimate, 3);
        assert!(structure.ddl.contains("createIndex"), "{}", structure.ddl);

        assert!(client.explain("use x").await.is_err());
        let plan = client
            .explain("db.people.find({ name: 'Ada' }).sort({ age: 1 })")
            .await
            .expect("plan");
        assert!(plan.text.contains("Winning plan"), "{}", plan.text);
        let session = client.session().await.expect("session");
        let switched = session
            .execute(
                &format!("use {database}\ndb.people.find({{ name: 'Ada' }})"),
                ExecuteOptions::default(),
                CancelToken::new(),
            )
            .await
            .expect("session");
        assert_eq!(rows(&switched[1]).row_count(), 1);
        let again = session
            .execute(
                "db.people.estimatedDocumentCount()",
                ExecuteOptions::default(),
                CancelToken::new(),
            )
            .await
            .expect("again");
        assert_eq!(rows(&again[0]).value(0, 0), Value::Int(3));

        client
            .execute("db.dropDatabase()", options, CancelToken::new())
            .await
            .expect("drop");
        client.close().await;
    });
}

fn assert_send<T: Send>(_: &T) {}

#[test]
fn public_futures_stay_send_for_every_driver() {
    runtime::block_on(async {
        let Ok(client) = Client::connect(ConnectParams::new(domain::DriverKind::DuckDb)).await
        else {
            return;
        };
        let execute = client.execute("SELECT 1", ExecuteOptions::default(), CancelToken::new());
        assert_send(&execute);
        drop(execute);
        assert_send(&client.catalog(None));
        assert_send(&client.structure("main", "t"));
        assert_send(&client.explain("SELECT 1"));
        assert_send(&client.session());
        let session = client.session().await.expect("session");
        assert_send(&session.execute("SELECT 1", ExecuteOptions::default(), CancelToken::new()));
    });
}

#[test]
#[ignore = "needs CRYO_TEST_CLICKHOUSE_URL"]
fn clickhouse_http_queries_catalog_and_structure() {
    let Some(params) = params("CRYO_TEST_CLICKHOUSE_URL") else {
        return;
    };
    runtime::block_on(async {
        let client = Client::connect(params).await.expect("connect");
        assert!(
            client
                .server_version()
                .await
                .expect("version")
                .to_string()
                .starts_with("ClickHouse ")
        );
        let database = format!("cryo_{}", suffix());
        run_ok(&client, &format!("CREATE DATABASE {database}")).await;
        let options = ExecuteOptions {
            database: Some(database.clone()),
            ..ExecuteOptions::default()
        };
        let script = "CREATE TABLE events (id UInt64, kind LowCardinality(String), amount Decimal(10, 2), at DateTime, tags Array(String), note Nullable(String), INDEX kind_idx kind TYPE set(10) GRANULARITY 1) ENGINE = MergeTree ORDER BY (kind, id) COMMENT 'raw events';\n\
            INSERT INTO events VALUES (1, 'click', 1.50, '2024-01-02 03:04:05', ['a'], NULL), (2, 'view', 0.10, '2024-01-03 00:00:00', [], 'x');\n\
            SELECT id, kind, amount, at, tags, note FROM events ORDER BY id;\n\
            SELECT count() AS n FROM numbers(10)";
        let outcomes = client
            .execute(script, options.clone(), CancelToken::new())
            .await
            .expect("run");
        assert!(
            outcomes.iter().all(StatementOutcome::is_ok),
            "{outcomes:#?}"
        );
        assert_eq!(outcomes[1].rows_affected(), Some(2));
        let found = rows(&outcomes[2]);
        assert_eq!(found.row_count(), 2);
        assert_eq!(found.value(0, 0), Value::Int(1));
        assert_eq!(found.columns()[0].ty, ColumnType::BigInt);
        assert_eq!(found.value(0, 2), text("1.50"));
        assert_eq!(found.value(0, 3), text("2024-01-02 03:04:05"));
        assert_eq!(found.value(0, 4), text("[\"a\"]"));
        assert_eq!(found.value(0, 5), Value::Null);
        assert_eq!(rows(&outcomes[3]).value(0, 0), Value::Int(10));

        let limited = client
            .execute(
                "SELECT number FROM numbers(1000000)",
                options.clone().with_row_limit(Some(5)),
                CancelToken::new(),
            )
            .await
            .expect("limited");
        assert_eq!(rows(&limited[0]).row_count(), 5);
        assert!(rows(&limited[0]).is_truncated());

        let syntax = client
            .execute("SELECT * FORM events", options.clone(), CancelToken::new())
            .await
            .expect("syntax");
        assert!(
            matches!(
                syntax[0].error(),
                Some(DbError::Syntax {
                    position: Some(_),
                    ..
                })
            ),
            "{syntax:?}"
        );
        let read_only = ExecuteOptions {
            read_only: true,
            ..options.clone()
        };
        let blocked = client
            .execute(
                "SELECT 1; INSERT INTO events VALUES (3, 'x', 0, now(), [], NULL)",
                read_only.clone(),
                CancelToken::new(),
            )
            .await
            .expect("blocked");
        assert!(blocked[0].is_ok());
        assert_eq!(blocked[1].error(), Some(&DbError::ReadOnlyStatement));
        let rejected = client
            .execute(
                "WITH 1 AS x SELECT x; SELECT * FROM events INTO OUTFILE '/tmp/x'",
                read_only,
                CancelToken::new(),
            )
            .await
            .expect("outfile");
        assert!(rejected[1].error().is_some());

        let catalog = client.catalog(Some(&database)).await.expect("catalog");
        let node = find(&catalog, &database).expect("database");
        let events = find(&node.children, "events").expect("table");
        assert_eq!(events.kind, ObjectKind::Table);
        assert!(
            events
                .children
                .iter()
                .any(|column| &*column.name == "kind" && column.kind == ObjectKind::PrimaryKey)
        );

        let structure = client
            .structure(&database, "events")
            .await
            .expect("structure");
        assert_eq!(structure.columns.len(), 6);
        assert!(structure.columns[5].nullable);
        assert!(structure.indexes.iter().any(|index| index.primary));
        assert!(
            structure
                .indexes
                .iter()
                .any(|index| &*index.name == "kind_idx")
        );
        assert!(structure.ddl.contains("MergeTree"), "{}", structure.ddl);
        assert_eq!(structure.stats.rows_estimate, 2);
        assert_eq!(
            client
                .completion_columns(Some(&database), "events")
                .await
                .expect("columns")
                .len(),
            6
        );
        let plan = client
            .explain(&format!(
                "SELECT * FROM {database}.events WHERE kind = 'click'"
            ))
            .await
            .expect("plan");
        assert!(!plan.text.is_empty());

        let session = client.session().await.expect("session");
        session
            .execute("CREATE TEMPORARY TABLE scratch (n UInt8) ENGINE = Memory; INSERT INTO scratch VALUES (7)", ExecuteOptions::default(), CancelToken::new())
            .await
            .expect("temp");
        let scratch = session
            .execute(
                "SELECT n FROM scratch",
                ExecuteOptions::default(),
                CancelToken::new(),
            )
            .await
            .expect("scratch");
        assert_eq!(rows(&scratch[0]).value(0, 0), Value::Int(7));

        let cancel = CancelToken::new();
        let trigger = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            trigger.cancel();
        });
        let started = Instant::now();
        let slow = client
            .execute(
                "SELECT sleepEachRow(1) FROM numbers(30) SETTINGS max_block_size = 1",
                options.clone(),
                cancel,
            )
            .await
            .expect("slow");
        assert_eq!(slow[0].error(), Some(&DbError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(5));

        run_ok(&client, &format!("DROP DATABASE {database}")).await;
        client.close().await;
    });
}

#[test]
#[ignore = "needs CRYO_TEST_CASSANDRA_URL"]
fn cassandra_cql_catalog_and_structure() {
    let Some(params) = params("CRYO_TEST_CASSANDRA_URL") else {
        return;
    };
    runtime::block_on(async {
        let client = Client::connect(params).await.expect("connect");
        let version = client.server_version().await.expect("version");
        assert!(
            version.raw.contains("Cassandra") || version.raw.contains("Scylla"),
            "{version:?}"
        );
        let keyspace = format!("cryo_{}", suffix());
        run_ok(
            &client,
            &format!(
                "CREATE KEYSPACE {keyspace} WITH replication = {{'class': 'SimpleStrategy', 'replication_factor': 1}};\n\
                 USE {keyspace};\n\
                 CREATE TABLE events (tenant uuid, day date, ts timestamp, kind text, payload map<text, int>, PRIMARY KEY ((tenant, day), ts)) WITH CLUSTERING ORDER BY (ts DESC) AND comment = 'raw';\n\
                 CREATE INDEX events_kind ON events (kind);\n\
                 INSERT INTO events (tenant, day, ts, kind, payload) VALUES (5b6962dd-3f90-4c93-8f61-eabfa4a803e2, '2024-01-02', '2024-01-02 03:04:05+0000', 'click', {{'a': 1}});\n\
                 INSERT INTO events (tenant, day, ts, kind) VALUES (5b6962dd-3f90-4c93-8f61-eabfa4a803e2, '2024-01-02', '2024-01-02 04:00:00+0000', 'view')"
            ),
        )
        .await;
        let options = ExecuteOptions {
            database: Some(keyspace.clone()),
            ..ExecuteOptions::default()
        };
        let outcomes = client
            .execute(
                "SELECT tenant, ts, kind, payload FROM events",
                options.clone(),
                CancelToken::new(),
            )
            .await
            .expect("select");
        let found = rows(&outcomes[0]);
        assert_eq!(found.row_count(), 2, "{outcomes:#?}");
        assert_eq!(found.columns()[0].ty, ColumnType::Uuid);
        assert_eq!(found.value(0, 2), text("view"));
        assert_eq!(found.columns()[3].ty, ColumnType::Json);
        let limited = client
            .execute(
                "SELECT * FROM events",
                options.clone().with_row_limit(Some(1)),
                CancelToken::new(),
            )
            .await
            .expect("limited");
        assert!(rows(&limited[0]).is_truncated());
        let read_only = ExecuteOptions {
            read_only: true,
            ..options.clone()
        };
        let blocked = client
            .execute(
                "SELECT * FROM events; TRUNCATE events",
                read_only,
                CancelToken::new(),
            )
            .await
            .expect("blocked");
        assert!(blocked[0].is_ok());
        assert_eq!(blocked[1].error(), Some(&DbError::ReadOnlyStatement));
        let syntax = client
            .execute("SELEC * FROM events", options.clone(), CancelToken::new())
            .await
            .expect("syntax");
        assert!(
            matches!(syntax[0].error(), Some(DbError::Syntax { .. })),
            "{syntax:?}"
        );

        let catalog = client.catalog(Some(&keyspace)).await.expect("catalog");
        let node = find(&catalog, &keyspace).expect("keyspace");
        let events = find(&node.children, "events").expect("table");
        let keys: Vec<&str> = events
            .children
            .iter()
            .filter(|column| column.kind == ObjectKind::PrimaryKey)
            .map(|column| &*column.name)
            .collect();
        assert_eq!(keys, ["tenant", "day", "ts"]);

        let structure = client
            .structure(&keyspace, "events")
            .await
            .expect("structure");
        assert!(
            structure.ddl.contains("PRIMARY KEY ((tenant, day), ts)"),
            "{}",
            structure.ddl
        );
        assert!(
            structure.ddl.contains("CLUSTERING ORDER BY (ts DESC)"),
            "{}",
            structure.ddl
        );
        assert!(
            structure
                .indexes
                .iter()
                .any(|index| &*index.name == "events_kind")
        );
        assert_eq!(structure.comment.as_deref(), Some("raw"));
        assert_eq!(
            client
                .completion_columns(Some(&keyspace), "events")
                .await
                .expect("columns")
                .len(),
            5
        );
        assert!(client.explain("SELECT * FROM events").await.is_err());

        run_ok(&client, &format!("DROP KEYSPACE {keyspace}")).await;
        client.close().await;
    });
}

#[test]
#[ignore = "needs CRYO_TEST_MSSQL_URL"]
fn sql_server_batches_catalog_and_structure() {
    let Some(params) = params("CRYO_TEST_MSSQL_URL") else {
        return;
    };
    runtime::block_on(async {
        let client = Client::connect(params).await.expect("connect");
        assert!(
            client
                .server_version()
                .await
                .expect("version")
                .raw
                .contains("SQL Server")
        );
        assert_eq!(client.default_schema(), "dbo");
        let database = format!("cryo_{}", suffix());
        run_ok(&client, &format!("CREATE DATABASE [{database}]")).await;
        let options = ExecuteOptions {
            database: Some(database.clone()),
            ..ExecuteOptions::default()
        };
        let script = "CREATE TABLE dbo.users (id int IDENTITY(1,1) CONSTRAINT PK_users PRIMARY KEY, email nvarchar(120) NOT NULL CONSTRAINT UQ_users_email UNIQUE, score decimal(10,2) NULL, born date NULL, active bit NOT NULL DEFAULT 1, uid uniqueidentifier NOT NULL DEFAULT NEWID(), CONSTRAINT CK_score CHECK (score >= 0))\n\
            GO\n\
            CREATE TABLE dbo.orders (id bigint NOT NULL PRIMARY KEY, user_id int NULL CONSTRAINT FK_orders_users REFERENCES dbo.users(id) ON DELETE CASCADE, total money NOT NULL, at datetime2(3) NOT NULL DEFAULT SYSUTCDATETIME())\n\
            CREATE INDEX IX_orders_user ON dbo.orders (user_id) INCLUDE (total)\n\
            GO\n\
            CREATE VIEW dbo.rich AS SELECT id, email FROM dbo.users WHERE score > 10\n\
            GO\n\
            CREATE PROCEDURE dbo.top_users @limit int AS SELECT TOP (@limit) * FROM dbo.users ORDER BY score DESC\n\
            GO\n\
            INSERT INTO dbo.users (email, score, born) VALUES (N'ada@x', 12.50, '1815-12-10'), (N'linus@x', 3, NULL)\n\
            GO\n\
            INSERT INTO dbo.orders (id, user_id, total) SELECT COALESCE(MAX(id), 9) + 1, 1, 9.99 FROM dbo.orders\n\
            GO 2\n\
            SELECT id, email, score, born, active FROM dbo.users ORDER BY id; SELECT COUNT(*) AS n FROM dbo.orders\n\
            GO";
        let outcomes = client
            .execute(script, options.clone(), CancelToken::new())
            .await
            .expect("run");
        assert!(
            outcomes.iter().all(StatementOutcome::is_ok),
            "{outcomes:#?}"
        );
        assert_eq!(outcomes.len(), 9);
        assert_eq!(outcomes[4].rows_affected(), Some(2));
        assert_eq!(outcomes[5].rows_affected(), Some(1));
        assert_eq!(outcomes[6].rows_affected(), Some(1));
        assert_eq!(rows(&outcomes[8]).value(0, 0), Value::Int(2));
        let outcomes = client
            .execute("SELECT id, email, score, born, active FROM dbo.users ORDER BY id; SELECT COUNT(*) AS n FROM dbo.orders", options.clone(), CancelToken::new())
            .await
            .expect("select");
        assert_eq!(outcomes.len(), 2, "{outcomes:#?}");
        let users = rows(&outcomes[0]);
        assert_eq!(users.row_count(), 2);
        assert_eq!(users.value(0, 0), Value::Int(1));
        assert_eq!(users.value(0, 1), text("ada@x"));
        assert_eq!(users.value(0, 2), text("12.50"));
        assert_eq!(users.value(0, 3), text("1815-12-10"));
        assert_eq!(users.value(0, 4), Value::Bool(true));
        assert_eq!(users.value(1, 3), Value::Null);
        assert_eq!(users.columns()[2].ty, ColumnType::Decimal);
        assert_eq!(rows(&outcomes[1]).value(0, 0), Value::Int(2));

        let limited = client
            .execute(
                "SELECT TOP 100000 a.object_id FROM sys.all_objects a CROSS JOIN sys.all_objects b",
                options.clone().with_row_limit(Some(5)),
                CancelToken::new(),
            )
            .await
            .expect("limited");
        assert_eq!(rows(&limited[0]).row_count(), 5);
        assert!(rows(&limited[0]).is_truncated());
        let after = client
            .execute("SELECT 1 AS one", options.clone(), CancelToken::new())
            .await
            .expect("after");
        assert_eq!(rows(&after[0]).value(0, 0), Value::Int(1));

        let syntax = client
            .execute("SELECT 1\nSELEC 2", options.clone(), CancelToken::new())
            .await
            .expect("syntax");
        assert!(
            matches!(
                syntax[0].error(),
                Some(DbError::Syntax {
                    position: Some(9),
                    ..
                })
            ),
            "{syntax:?}"
        );
        let read_only = ExecuteOptions {
            read_only: true,
            ..options.clone()
        };
        let blocked = client
            .execute(
                "SELECT 1\nGO\nSELECT 1 DELETE FROM dbo.orders",
                read_only,
                CancelToken::new(),
            )
            .await
            .expect("blocked");
        assert!(blocked[0].is_ok());
        assert_eq!(blocked[1].error(), Some(&DbError::ReadOnlyStatement));

        let catalog = client.catalog(Some(&database)).await.expect("catalog");
        let node = find(&catalog, &database).expect("database");
        let dbo = find(&node.children, "dbo").expect("dbo");
        let users = find(&dbo.children, "users").expect("users");
        assert_eq!(users.children[0].kind, ObjectKind::PrimaryKey);
        assert_eq!(users.children[1].detail.as_deref(), Some("nvarchar(120)"));
        assert!(find(&dbo.children, "rich").is_some_and(|view| view.kind == ObjectKind::View));
        assert!(
            find(&dbo.children, "top_users")
                .is_some_and(|routine| routine.detail.as_deref() == Some("(@limit int)"))
        );

        let structure = client
            .structure(&format!("{database}.dbo"), "orders")
            .await
            .expect("structure");
        assert_eq!(structure.columns.len(), 4);
        assert!(structure.columns[0].primary_key);
        assert_eq!(structure.foreign_keys.len(), 1);
        assert_eq!(
            structure.foreign_keys[0].on_delete,
            domain::ReferentialAction::Cascade
        );
        assert!(
            structure
                .indexes
                .iter()
                .any(|index| &*index.name == "IX_orders_user")
        );
        assert!(
            structure.ddl.contains("REFERENCES [dbo].[users]"),
            "{}",
            structure.ddl
        );
        assert_eq!(structure.stats.rows_estimate, 2);

        let session = client.session().await.expect("session");
        let in_session = session
            .execute(&format!("USE [{database}]\nGO\nCREATE TABLE #scratch (n int)\nINSERT INTO #scratch VALUES (7)\nGO\nSELECT n FROM #scratch"), ExecuteOptions::default(), CancelToken::new())
            .await
            .expect("session");
        assert!(
            in_session.iter().all(StatementOutcome::is_ok),
            "{in_session:#?}"
        );
        let again = session
            .execute(
                "SELECT n FROM #scratch",
                ExecuteOptions::default(),
                CancelToken::new(),
            )
            .await
            .expect("again");
        assert_eq!(rows(&again[0]).value(0, 0), Value::Int(7));
        let plan = client
            .explain("SELECT * FROM sys.objects WHERE object_id = 1")
            .await
            .expect("plan");
        assert!(!plan.text.is_empty());
        assert_eq!(
            client
                .completion_columns(None, "objects")
                .await
                .map(|columns| columns.len())
                .unwrap_or(0),
            0
        );

        let cancel = CancelToken::new();
        let trigger = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            trigger.cancel();
        });
        let started = Instant::now();
        let slow = client
            .execute(
                "WAITFOR DELAY '00:00:30'",
                ExecuteOptions::default(),
                cancel,
            )
            .await
            .expect("slow");
        assert_eq!(slow[0].error(), Some(&DbError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(5));

        drop(session);
        run_ok(&client, &format!("ALTER DATABASE [{database}] SET SINGLE_USER WITH ROLLBACK IMMEDIATE\nGO\nDROP DATABASE [{database}]")).await;
        client.close().await;
    });
}

#[test]
#[ignore = "needs CRYO_TEST_REDIS_CLUSTER_URL"]
fn redis_cluster_follows_keys_to_their_nodes() {
    let Some(params) = params("CRYO_TEST_REDIS_CLUSTER_URL") else {
        return;
    };
    runtime::block_on(async {
        let client = Client::connect(params).await.expect("connect");
        let tag = suffix();
        let mut script = String::new();
        for index in 0..24 {
            script.push_str(&format!("SET cryo:{tag}:k{index} v{index}\n"));
        }
        script.push_str(&format!("HSET cryo:{tag}:hash name Ada\n"));
        for index in 0..24 {
            script.push_str(&format!("GET cryo:{tag}:k{index}\n"));
        }
        let outcomes = run_ok(&client, &script).await;
        assert_eq!(outcomes.len(), 49);
        for index in 0..24 {
            assert_eq!(
                rows(&outcomes[25 + index]).value(0, 0),
                text(&format!("v{index}"))
            );
        }
        let catalog = client.catalog(None).await.expect("catalog");
        let db0 = find(&catalog, "db0").expect("db0");
        let pattern = find(&db0.children, "cryo:*").expect("cryo pattern");
        let seen = (0..24)
            .filter(|index| find(&pattern.children, &format!("cryo:{tag}:k{index}")).is_some())
            .count();
        assert_eq!(seen, 24, "keys from every master are listed");
        let structure = client
            .structure("db0", &format!("cryo:{tag}:hash"))
            .await
            .expect("structure on the owning node");
        assert!(
            structure
                .columns
                .iter()
                .any(|column| &*column.name == "name")
        );
        let mut cleanup = String::new();
        for index in 0..24 {
            cleanup.push_str(&format!("DEL cryo:{tag}:k{index}\n"));
        }
        cleanup.push_str(&format!("DEL cryo:{tag}:hash"));
        run_ok(&client, &cleanup).await;
        client.close().await;
    });
}

#[test]
#[ignore = "needs CRYO_TEST_REDIS_SENTINEL_URL and CRYO_TEST_REDIS_SENTINEL_MASTER"]
fn redis_sentinel_leads_to_the_master() {
    let Some(mut params) = params("CRYO_TEST_REDIS_SENTINEL_URL") else {
        return;
    };
    let master = std::env::var("CRYO_TEST_REDIS_SENTINEL_MASTER").expect("master name");
    params.options = vec![(String::from("sentinel_master"), master)];
    runtime::block_on(async {
        let client = Client::connect(params.clone()).await.expect("connect");
        let tag = suffix();
        let outcomes = run_ok(
            &client,
            &format!("SET cryo:{tag}:s 1\nGET cryo:{tag}:s\nDEL cryo:{tag}:s\nROLE"),
        )
        .await;
        assert_eq!(rows(&outcomes[1]).value(0, 0), text("1"));
        assert_eq!(rows(&outcomes[3]).value(0, 1), text("master"));
        client.close().await;
        params.options = vec![(String::from("sentinel_master"), String::from("nope"))];
        let missing = Client::connect(params).await;
        assert!(
            matches!(&missing, Err(DbError::InvalidConfig(message)) if message.contains("nope")),
            "{missing:?}"
        );
    });
}

#[test]
#[ignore = "needs CRYO_TEST_ES_URL with the cryo-orders test index"]
fn elasticsearch_sql_rest_catalog_and_structure() {
    let Some(params) = params("CRYO_TEST_ES_URL") else {
        return;
    };
    runtime::block_on(async {
        let client = Client::connect(params).await.expect("connect");
        assert!(client.ping().await.is_ok());
        let version = client.server_version().await.expect("version");
        assert!(
            version.to_string().starts_with("Elasticsearch "),
            "{version}"
        );

        let outcomes = run_ok(
            &client,
            "SELECT customer, total, items, paid, created_at, address.city FROM \"cryo-orders\" ORDER BY items LIMIT 3",
        )
        .await;
        let first = rows(&outcomes[0]);
        assert_eq!(first.row_count(), 3);
        let names: Vec<&str> = first.columns().iter().map(|column| &*column.name).collect();
        assert_eq!(
            names,
            [
                "customer",
                "total",
                "items",
                "paid",
                "created_at",
                "address.city"
            ]
        );
        assert_eq!(first.value(0, 0), text("customer-1"));
        assert_eq!(first.value(0, 1), Value::Float(3.5));
        assert_eq!(first.value(0, 2), Value::Int(1));
        assert_eq!(first.value(0, 3), Value::Bool(false));
        assert_eq!(first.columns()[1].ty, ColumnType::Decimal);
        assert_eq!(first.columns()[4].ty, ColumnType::Timestamp);

        let counted = run_ok(&client, "SELECT COUNT(*) AS n FROM \"cryo-orders\"").await;
        assert_eq!(rows(&counted[0]).value(0, 0), Value::Int(25));

        let limited = client
            .execute(
                "SELECT items FROM \"cryo-orders\"",
                ExecuteOptions::default().with_row_limit(Some(10)),
                CancelToken::new(),
            )
            .await
            .expect("limited");
        let limited = rows(&limited[0]);
        assert_eq!(limited.row_count(), 10);
        assert!(limited.is_truncated());

        let searched = run_ok(
            &client,
            "POST /cryo-orders/_search {\"size\": 2, \"query\": {\"term\": {\"paid\": true}}, \"sort\": [{\"items\": \"asc\"}]}",
        )
        .await;
        let hits = rows(&searched[0]);
        assert_eq!(hits.row_count(), 2);
        assert_eq!(&*hits.columns()[0].name, "_id");
        assert!(
            hits.columns()
                .iter()
                .any(|column| &*column.name == "customer")
        );

        let cat = run_ok(&client, "GET _cat/indices/cryo-orders").await;
        assert_eq!(rows(&cat[0]).row_count(), 1);

        let blocked = client
            .execute(
                "SELECT 1; DELETE /cryo-orders; POST /cryo-orders/_doc {\"a\": 1}; POST /cryo-orders/_count",
                ExecuteOptions {
                    continue_on_error: true,
                    ..ExecuteOptions::read_only()
                },
                CancelToken::new(),
            )
            .await
            .expect("read only run");
        assert!(blocked[0].is_ok());
        assert_eq!(blocked[1].error(), Some(&DbError::ReadOnlyStatement));
        assert_eq!(blocked[2].error(), Some(&DbError::ReadOnlyStatement));
        assert!(blocked[3].is_ok(), "{:?}", blocked[3].error());

        let wrong = run(&client, "SELECT nope FROM \"cryo-orders\"").await;
        assert!(
            matches!(wrong[0].error(), Some(DbError::Server { .. })),
            "{wrong:?}"
        );
        let missing = run(&client, "GET /no-such-index-cryo/_search").await;
        assert!(matches!(missing[0].error(), Some(DbError::Server { .. })));

        let catalog = client.catalog(None).await.expect("catalog");
        let database = catalog.first().expect("database");
        let index = find(&database.children, "cryo-orders")
            .or_else(|| {
                database
                    .children
                    .iter()
                    .find_map(|group| find(&group.children, "cryo-orders"))
            })
            .expect("index in the catalog");
        assert!(
            index
                .children
                .iter()
                .any(|column| &*column.name == "address.city")
        );

        let structure = client
            .structure("", "cryo-orders")
            .await
            .expect("structure");
        let fields: Vec<&str> = structure
            .columns
            .iter()
            .map(|column| &*column.name)
            .collect();
        assert!(fields.contains(&"address.zip") && fields.contains(&"total"));
        assert_eq!(structure.stats.rows_estimate, 25);
        assert!(structure.ddl.contains("\"properties\""));
        assert!(client.structure("", "../_cluster").await.is_err());

        let plan = client
            .explain("SELECT customer FROM \"cryo-orders\" WHERE paid = true")
            .await
            .expect("explain");
        assert!(plan.text.contains("query"), "{}", plan.text);
        client.close().await;
    });
}

#[test]
#[ignore = "needs CRYO_TEST_ES_BAD_URL pointing at a secured server with wrong credentials"]
fn elasticsearch_rejects_wrong_credentials() {
    let Some(params) = params("CRYO_TEST_ES_BAD_URL") else {
        return;
    };
    runtime::block_on(async {
        let mut anonymous = params.clone();
        anonymous.user = None;
        anonymous.password = None;
        for attempt in [params, anonymous] {
            let failed = Client::connect(attempt).await;
            assert!(
                matches!(failed, Err(DbError::AuthFailed { .. })),
                "{:?}",
                failed.err()
            );
        }
    });
}

fn column_names(outcome: &StatementOutcome) -> Vec<String> {
    rows(outcome)
        .columns()
        .iter()
        .map(|column| column.name.to_string())
        .collect()
}

fn column_values(outcome: &StatementOutcome, column: usize) -> Vec<Value> {
    let result = rows(outcome);
    (0..result.row_count())
        .map(|row| result.value(row, column))
        .collect()
}

#[test]
#[ignore = "needs CRYO_TEST_REDIS_URL"]
fn redis_grid_edits_are_saved_and_guarded() {
    let Some(params) = params("CRYO_TEST_REDIS_URL") else {
        return;
    };
    runtime::block_on(async {
        let client = Client::connect(params).await.expect("connect");
        let tag = suffix();
        let key = |name: &str| format!("{{cryo:{tag}}}:{name}");
        let (h, l, s, z, t) = (key("h"), key("l"), key("s"), key("z"), key("t"));
        run_ok(
            &client,
            &format!(
                "HSET {h} a 1 b 2\nRPUSH {l} x y z w\nSADD {s} m1 m2\nZADD {z} 1 one 2 two\nSET {t} hello EX 1000"
            ),
        )
        .await;
        let read = format!(
            "HGETALL {h}\nLRANGE {l} 0 99\nSMEMBERS {s}\nZRANGE {z} 0 99 WITHSCORES\nGET {t}"
        );
        let before = run_ok(&client, &read).await;
        assert_eq!(column_names(&before[0]), ["field", "value"]);
        assert_eq!(column_names(&before[1]), ["#", "value"]);
        assert_eq!(column_names(&before[2]), ["#", "member"]);
        assert_eq!(column_names(&before[3]), ["member", "score"]);
        assert_eq!(column_names(&before[4]), ["value"]);
        assert_eq!(rows(&before[1]).value(1, 0), Value::Int(2));
        for statement in [&read[..], "GET a", "HGETALL a"] {
            for line in statement.lines() {
                assert!(db::key_read(line).is_some(), "{line}");
            }
        }

        let apply = async |statements: &[String]| client.apply_key_edits(statements, None).await;
        apply(&[
            format!("HSET {h} a 10"),
            format!("HDEL {h} b\nHSETNX {h} c 3"),
        ])
        .await
        .expect("hash edits");
        let removed = "\"\\x00cryo:removed\\x00\"";
        apply(&[
            format!("LSET {l} 1 {removed}"),
            format!("LSET {l} 3 W"),
            format!("RPUSH {l} new"),
            format!("LREM {l} 0 {removed}"),
        ])
        .await
        .expect("list edits");
        apply(&[format!("SREM {s} m1\nSADD {s} m9")])
            .await
            .expect("set edits");
        apply(&[
            format!("ZADD {z} XX 5 one"),
            format!("ZREM {z} two\nZADD {z} NX 2 deux"),
        ])
        .await
        .expect("sorted set edits");
        apply(&[format!("SET {t} \"bye now\" KEEPTTL")])
            .await
            .expect("string edit");

        let after = run_ok(
            &client,
            &format!("{read}\nTTL {t}\nHGET {h} a\nHGET {h} c\nHEXISTS {h} b"),
        )
        .await;
        assert_eq!(rows(&after[0]).row_count(), 2);
        assert_eq!(rows(&after[6]).value(0, 0), text("10"));
        assert_eq!(rows(&after[7]).value(0, 0), text("3"));
        assert_eq!(rows(&after[8]).value(0, 0), Value::Int(0));
        assert_eq!(
            column_values(&after[1], 1),
            [text("x"), text("z"), text("W"), text("new")]
        );
        let mut members = column_values(&after[2], 1);
        members.sort_by_key(|value| format!("{value:?}"));
        assert_eq!(members, [text("m2"), text("m9")]);
        assert_eq!(column_values(&after[3], 0), [text("deux"), text("one")]);
        assert_eq!(
            column_values(&after[3], 1),
            [Value::Float(2.0), Value::Float(5.0)]
        );
        assert_eq!(rows(&after[4]).value(0, 0), text("bye now"));
        assert!(matches!(rows(&after[5]).value(0, 0), Value::Int(ttl) if ttl > 900));

        let refused = async |statements: &[String], needle: &str| {
            let error = client
                .apply_key_edits(statements, None)
                .await
                .expect_err("refused")
                .to_string();
            assert!(error.contains(needle), "{error}");
        };
        refused(&[format!("HSET {h} gone 1")], "no longer in").await;
        refused(&[format!("HSETNX {h} a 1")], "already exists").await;
        refused(&[format!("HSET {l} a 1")], "is now a list").await;
        refused(&[format!("HSET {} a 1", key("nokey"))], "no longer exists").await;
        refused(&[format!("LSET {l} 99 v")], "fewer items").await;
        refused(&[format!("ZADD {z} XX 1 nobody")], "no longer in").await;
        refused(
            &[format!("HSET {h} a 1"), format!("HSET {l} a 1")],
            "one key",
        )
        .await;
        refused(&[String::from("FLUSHALL")], "").await;
        refused(&[format!("HSET {h} a 1 b 2")], "Fill in").await;
        refused(
            &[format!("HSET {h} a 99"), format!("HSET {h} gone 1")],
            "no longer in",
        )
        .await;
        let unchanged = run_ok(&client, &format!("HGET {h} a\nLLEN {l}")).await;
        assert_eq!(rows(&unchanged[0]).value(0, 0), text("10"));
        assert_eq!(rows(&unchanged[1]).value(0, 0), Value::Int(4));

        run_ok(
            &client,
            &format!("DEL {h}\nDEL {l}\nDEL {s}\nDEL {z}\nDEL {t}"),
        )
        .await;
        client.close().await;
    });
}

#[test]
#[ignore = "needs CRYO_TEST_REDIS_CLUSTER_URL"]
fn redis_cluster_sessions_run_transactions_on_the_owning_node() {
    let Some(params) = params("CRYO_TEST_REDIS_CLUSTER_URL") else {
        return;
    };
    runtime::block_on(async {
        let client = Client::connect(params).await.expect("connect");
        let session = client.session().await.expect("session");
        let tag = suffix();
        let execute = async |script: &str| {
            session
                .execute(script, ExecuteOptions::default(), CancelToken::new())
                .await
                .expect("execute")
        };
        for index in 0..12 {
            let slot = format!("{{cryo:{tag}:{index}}}");
            let outcomes = execute(&format!(
                "MULTI\nSET {slot}:a v{index}\nINCRBY {slot}:n {index}\nINCR {slot}:n\nEXEC\nGET {slot}:a"
            ))
            .await;
            assert!(
                outcomes.iter().all(StatementOutcome::is_ok),
                "{outcomes:#?}"
            );
            assert_eq!(rows(&outcomes[1]).value(0, 0), text("QUEUED"));
            assert_eq!(rows(&outcomes[4]).row_count(), 3);
            assert_eq!(rows(&outcomes[5]).value(0, 0), text(&format!("v{index}")));
            let stored = run_ok(&client, &format!("GET {slot}:n")).await;
            assert_eq!(rows(&stored[0]).value(0, 0), text(&(index + 1).to_string()));
        }
        let discarded = execute(&format!(
            "MULTI\nSET {{cryo:{tag}:0}}:a other\nDISCARD\nGET {{cryo:{tag}:0}}:a"
        ))
        .await;
        assert_eq!(rows(&discarded[3]).value(0, 0), text("v0"));
        let nested = execute("MULTI\nMULTI").await;
        assert!(nested[1].error().is_some());
        assert!(execute("DISCARD").await[0].is_ok());
        assert!(execute("EXEC").await[0].error().is_some());
        assert!(execute("DISCARD").await[0].error().is_some());
        let crossed = execute(&format!(
            "MULTI\nSET {{cryo:{tag}:0}}:a x\nSET {{cryo:{tag}:1}}:a y\nSET {{cryo:{tag}:2}}:a z\nSET {{cryo:{tag}:3}}:a w\nEXEC"
        ))
        .await;
        assert!(crossed[5].error().is_some(), "{crossed:#?}");
        let kept = run_ok(&client, &format!("GET {{cryo:{tag}:0}}:a")).await;
        assert_eq!(rows(&kept[0]).value(0, 0), text("v0"));
        let mut cleanup = String::new();
        for index in 0..12 {
            cleanup.push_str(&format!(
                "DEL {{cryo:{tag}:{index}}}:a\nDEL {{cryo:{tag}:{index}}}:n\n"
            ));
        }
        run_ok(&client, &cleanup).await;
        client.close().await;
    });
}
