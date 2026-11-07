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
    let client = Client::connect(params)
        .await
        .map_err(|error| error.to_string())?;
    let outcomes = client
        .execute("SELECT 1", ExecuteOptions::default(), CancelToken::new())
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
