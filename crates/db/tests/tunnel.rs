use std::{path::PathBuf, time::Duration};

use db::{
    CancelToken, Client, ConnectParams, ExecuteOptions,
    tunnel::{SshAuth, SshParams},
};
use domain::DriverKind;

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

fn ssh(auth: SshAuth, secret: &str) -> Option<SshParams> {
    db::tunnel::set_askpass_program(PathBuf::from(env("CRYO_SSH_TEST_ASKPASS")?));
    Some(SshParams {
        host: String::from("127.0.0.1"),
        port: env("CRYO_SSH_TEST_PORT")?.parse().ok()?,
        user: String::from("qa"),
        auth,
        key_path: env("CRYO_SSH_TEST_KEY").map(PathBuf::from),
        jump_host: None,
        secret: Some(secret.to_string()),
        use_agent: false,
        known_hosts_file: env("CRYO_SSH_TEST_KNOWN_HOSTS").map(PathBuf::from),
    })
}

fn params(ssh: SshParams) -> ConnectParams {
    let mut params = ConnectParams::new(DriverKind::Postgres);
    params.host = String::from("cryo-ssh-pg");
    params.port = Some(5432);
    params.user = Some(String::from("postgres"));
    params.password = Some(String::from("qa"));
    params.database = Some(String::from("postgres"));
    params.connect_timeout = Duration::from_secs(10);
    params.ssh = Some(ssh);
    params
}

async fn select_one(params: ConnectParams) -> Result<(), String> {
    run_one(params, "SELECT 1").await
}

async fn run_one(params: ConnectParams, statement: &str) -> Result<(), String> {
    let client = Client::connect(params)
        .await
        .map_err(|error| error.to_string())?;
    let outcomes = client
        .execute(statement, ExecuteOptions::default(), CancelToken::new())
        .await
        .map_err(|error| error.to_string())?;
    client.close().await;
    match outcomes.first().map(|outcome| outcome.is_ok()) {
        Some(true) => Ok(()),
        _ => Err(format!("{outcomes:?}")),
    }
}

#[test]
#[ignore = "needs the SSH bastion containers"]
fn connects_through_ssh_tunnels() {
    let Some(password) = ssh(SshAuth::Password, "qapass") else {
        return;
    };
    runtime::block_on(async {
        select_one(params(password)).await.expect("password auth");
        let key = ssh(SshAuth::Key, "keypass").expect("key params");
        select_one(params(key))
            .await
            .expect("key auth with passphrase");
        let wrong = ssh(SshAuth::Password, "nope").expect("wrong params");
        let error = select_one(params(wrong)).await.expect_err("wrong password");
        assert!(error.contains("authentication failed"), "{error}");
    });
}

#[test]
#[ignore = "needs the SSH bastion containers"]
fn refuses_changed_host_keys() {
    let Some(password) = ssh(SshAuth::Password, "qapass") else {
        return;
    };
    runtime::block_on(async {
        let error = select_one(params(password)).await.expect_err("changed key");
        assert!(error.contains("intercepting"), "{error}");
    });
}

#[test]
#[ignore = "needs the SSH bastion and a TLS Postgres behind it"]
fn verify_full_checks_the_real_host_through_a_tunnel() {
    let Some(ca) = env("CRYO_SSH_TLS_CA") else {
        return;
    };
    let Some(key) = ssh(SshAuth::Key, "keypass") else {
        return;
    };
    let host = env("CRYO_SSH_TLS_HOST").unwrap_or_else(|| String::from("db.cryo.test"));
    let mut base = params(key);
    base.host = host;
    base.ssl_mode = db::SslMode::VerifyFull;
    base.ssl_ca = Some(PathBuf::from(ca));
    runtime::block_on(async {
        select_one(base.clone())
            .await
            .expect("certificate matches the database host");
        let mut wrong = base.clone();
        wrong.host = env("CRYO_SSH_TLS_OTHER_HOST").unwrap_or_else(|| String::from("cryo-tls-pg"));
        let error = select_one(wrong)
            .await
            .expect_err("host not in the certificate");
        assert!(
            error.to_lowercase().contains("certificate") || error.to_lowercase().contains("name"),
            "{error}"
        );
        let mut ca_only = base;
        ca_only.ssl_mode = db::SslMode::VerifyCa;
        select_one(ca_only)
            .await
            .expect("verify-ca through the tunnel");
    });
}

#[test]
#[ignore = "needs the SSH bastion and a TLS MariaDB behind it"]
fn verify_identity_checks_the_real_host_through_a_tunnel_on_mariadb() {
    let (Some(ca), Some(host)) = (env("CRYO_SSH_TLS_CA"), env("CRYO_SSH_TLS_MARIADB_HOST")) else {
        return;
    };
    let Some(key) = ssh(SshAuth::Key, "keypass") else {
        return;
    };
    let mut base = ConnectParams::new(DriverKind::MariaDb);
    base.host = host;
    base.port = Some(3306);
    base.user = Some(String::from("root"));
    base.password = Some(String::from("qa"));
    base.connect_timeout = Duration::from_secs(10);
    base.ssh = Some(key);
    base.ssl_mode = db::SslMode::VerifyFull;
    base.ssl_ca = Some(PathBuf::from(ca));
    runtime::block_on(async {
        select_one(base.clone())
            .await
            .expect("certificate matches the database host");
        let mut wrong = base;
        wrong.host = String::from("cryo-tls-maria");
        select_one(wrong)
            .await
            .expect_err("host not in the certificate");
    });
}

#[test]
#[ignore = "needs the SSH bastion and a TLS Redis behind it"]
fn verify_full_checks_the_real_host_through_a_tunnel_on_redis() {
    let (Some(ca), Some(other)) = (env("CRYO_SSH_TLS_CA"), env("CRYO_SSH_TLS_REDIS_OTHER")) else {
        return;
    };
    let Some(key) = ssh(SshAuth::Key, "keypass") else {
        return;
    };
    let mut base = ConnectParams::new(DriverKind::Redis);
    base.host = env("CRYO_SSH_TLS_HOST").unwrap_or_else(|| String::from("db.cryo.test"));
    base.port = Some(6379);
    base.connect_timeout = Duration::from_secs(10);
    base.ssh = Some(key);
    base.ssl_mode = db::SslMode::VerifyFull;
    base.ssl_ca = Some(PathBuf::from(ca));
    runtime::block_on(async {
        run_one(base.clone(), "PING")
            .await
            .expect("certificate matches the database host");
        let mut wrong = base.clone();
        wrong.host = other;
        run_one(wrong, "PING")
            .await
            .expect_err("host not in the certificate");
        let mut ca_only = base;
        ca_only.ssl_mode = db::SslMode::VerifyCa;
        run_one(ca_only, "PING")
            .await
            .expect("verify-ca through the tunnel");
    });
}

#[test]
#[ignore = "needs the SSH bastion and an HTTPS server behind it"]
fn verify_full_checks_the_real_host_through_a_tunnel_on_clickhouse() {
    let (Some(ca), Some(host)) = (env("CRYO_SSH_TLS_CA"), env("CRYO_SSH_TLS_HTTPS_HOST")) else {
        return;
    };
    let Some(key) = ssh(SshAuth::Key, "keypass") else {
        return;
    };
    let mut base = ConnectParams::new(DriverKind::ClickHouse);
    base.host = host;
    base.port = Some(8443);
    base.connect_timeout = Duration::from_secs(10);
    base.ssh = Some(key);
    base.ssl_mode = db::SslMode::VerifyFull;
    base.ssl_ca = Some(PathBuf::from(ca));
    let tls = |error: &str| {
        let error = error.to_lowercase();
        error.contains("certificate") || error.contains("tls") || error.contains("ssl")
    };
    runtime::block_on(async {
        let error = run_one(base.clone(), "SELECT 1")
            .await
            .expect_err("not a ClickHouse server");
        assert!(!tls(&error), "TLS should pass: {error}");
        let mut wrong = base;
        wrong.host =
            env("CRYO_SSH_TLS_HTTPS_OTHER").unwrap_or_else(|| String::from("cryo-tls-https"));
        let error = run_one(wrong, "SELECT 1")
            .await
            .expect_err("host not in the certificate");
        assert!(tls(&error), "{error}");
    });
}
