use db::{
    CancelToken, Client, ConnectParams, DbError, ExecuteOptions,
    tools::{
        DumpFormat, DumpScope, RestoreOptions, dump_command, dump_tools, find_program,
        restore_command, restore_tools, run_tool, tool_target, tool_version,
    },
};
use domain::{DriverKind, ResultSet, Value};

fn params(variable: &str) -> Option<ConnectParams> {
    let Ok(url) = std::env::var(variable) else {
        eprintln!("skipping: set {variable} to run this test against a live server");
        return None;
    };
    Some(ConnectParams::from_url(&url).expect("valid test url"))
}

async fn run(client: &Client, sql: &str) {
    let outcomes = client
        .execute(sql, ExecuteOptions::default(), CancelToken::new())
        .await
        .expect("execute");
    for outcome in &outcomes {
        assert!(outcome.is_ok(), "{sql}: {:?}", outcome.error());
    }
}

async fn scalar(client: &Client, sql: &str) -> Value {
    let outcomes = client
        .execute(sql, ExecuteOptions::default(), CancelToken::new())
        .await
        .expect("execute");
    outcomes[0].rows().expect("rows").value(0, 0)
}

#[test]
#[ignore = "needs CRYO_TEST_PG_URL and the PostgreSQL client tools"]
fn postgres_backups_restore_into_another_database() {
    let Some(source) = params("CRYO_TEST_PG_URL") else {
        return;
    };
    let (Some(pg_dump), Some(pg_restore)) = (
        find_program(dump_tools(DriverKind::Postgres)),
        find_program(restore_tools(DriverKind::Postgres)),
    ) else {
        eprintln!("skipping: pg_dump and pg_restore are not installed");
        return;
    };
    let dir = std::env::temp_dir().join(format!("cryo-tools-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let archive = dir.join("backup.dump");
    let plain = dir.join("backup.sql");
    runtime::block_on(async {
        assert!(
            tool_version(pg_dump.clone())
                .await
                .is_some_and(|version| version.contains("pg_dump"))
        );
        let admin = Client::connect(source.clone()).await.expect("connect");
        run(&admin, "DROP DATABASE IF EXISTS cryo_restore_target").await;
        run(&admin, "CREATE DATABASE cryo_restore_target").await;
        run(
            &admin,
            "DROP TABLE IF EXISTS cryo_backup_probe; \
             CREATE TABLE cryo_backup_probe (id int PRIMARY KEY, note text); \
             INSERT INTO cryo_backup_probe VALUES (1, 'uno'), (2, 'dos'), (3, 'it''s')",
        )
        .await;

        let target = tool_target(source.clone()).await.expect("target");
        let spec = dump_command(
            &target,
            pg_dump.clone(),
            DumpFormat::Archive,
            DumpScope::Everything,
            &archive,
        )
        .expect("dump command");
        assert!(spec.args.iter().all(|argument| {
            source
                .password
                .as_deref()
                .is_none_or(|secret| !argument.to_string_lossy().contains(secret))
        }));
        run_tool(spec, CancelToken::new()).await.expect("pg_dump");
        assert!(std::fs::metadata(&archive).unwrap().len() > 0);

        let spec = dump_command(
            &target,
            pg_dump.clone(),
            DumpFormat::Sql,
            DumpScope::SchemaOnly,
            &plain,
        )
        .expect("plain command");
        run_tool(spec, CancelToken::new())
            .await
            .expect("plain dump");
        let text = std::fs::read_to_string(&plain).unwrap();
        assert!(text.contains("CREATE TABLE public.cryo_backup_probe"));
        assert!(!text.contains("uno"));

        let mut destination = source.clone();
        destination.database = Some(String::from("cryo_restore_target"));
        let restore_target = tool_target(destination.clone()).await.expect("target");
        let spec = restore_command(
            &restore_target,
            pg_restore.clone(),
            RestoreOptions::default(),
            &archive,
        )
        .expect("restore command");
        run_tool(spec, CancelToken::new())
            .await
            .expect("pg_restore");
        let restored = Client::connect(destination).await.expect("connect target");
        assert_eq!(
            scalar(&restored, "SELECT count(*)::int FROM cryo_backup_probe").await,
            Value::Int(3)
        );
        assert_eq!(
            scalar(&restored, "SELECT note FROM cryo_backup_probe WHERE id = 3").await,
            Value::Text("it's".into())
        );

        let again = restore_command(
            &restore_target,
            pg_restore.clone(),
            RestoreOptions::default(),
            &archive,
        )
        .expect("restore command");
        let failed = run_tool(again, CancelToken::new()).await;
        assert!(
            matches!(&failed, Err(DbError::Other(log)) if log.contains("already exists")),
            "{failed:?}"
        );
        assert_eq!(
            scalar(&restored, "SELECT count(*)::int FROM cryo_backup_probe").await,
            Value::Int(3)
        );

        let clean = restore_command(
            &restore_target,
            pg_restore,
            RestoreOptions {
                clean: true,
                keep_owners: false,
            },
            &archive,
        )
        .expect("restore command");
        run_tool(clean, CancelToken::new())
            .await
            .expect("clean restore");

        let mut wrong = source.clone();
        wrong.password = Some(String::from("definitely-not-the-password"));
        let wrong_target = tool_target(wrong).await.expect("target");
        let spec = dump_command(
            &wrong_target,
            pg_dump.clone(),
            DumpFormat::Archive,
            DumpScope::Everything,
            &dir.join("wrong.dump"),
        )
        .expect("dump command");
        let denied = run_tool(spec, CancelToken::new()).await;
        assert!(
            matches!(&denied, Err(DbError::Other(log)) if !log.contains("definitely-not")),
            "{denied:?}"
        );

        let cancel = CancelToken::new();
        cancel.cancel();
        let spec = dump_command(
            &target,
            pg_dump,
            DumpFormat::Archive,
            DumpScope::Everything,
            &dir.join("cancelled.dump"),
        )
        .expect("dump command");
        assert!(matches!(
            run_tool(spec, cancel).await,
            Err(DbError::Cancelled)
        ));

        restored.close().await;
        run(&admin, "DROP TABLE cryo_backup_probe").await;
        run(&admin, "DROP DATABASE cryo_restore_target").await;
        admin.close().await;
    });
    let _ = std::fs::remove_dir_all(&dir);
}
