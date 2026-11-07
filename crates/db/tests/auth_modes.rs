use db::{CancelToken, Client, ConnectParams, ExecuteOptions, SslMode, auth::AuthMode};
use domain::DriverKind;

fn params() -> Option<ConnectParams> {
    let port = std::env::var("CRYO_TLS_PG_PORT").ok()?.parse().ok()?;
    let mut params = ConnectParams::new(DriverKind::Postgres);
    params.host = String::from("127.0.0.1");
    params.port = Some(port);
    params.user = Some(String::from("postgres"));
    params.database = Some(String::from("postgres"));
    Some(params)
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
    outcomes
        .first()
        .filter(|outcome| outcome.is_ok())
        .map(|_| ())
        .ok_or_else(|| format!("{outcomes:?}"))
}

#[test]
#[ignore = "needs a TLS Postgres on CRYO_TLS_PG_PORT"]
fn token_command_feeds_the_password_over_tls() {
    let Some(mut base) = params() else {
        return;
    };
    base.auth = AuthMode::Token;
    base.ssl_mode = SslMode::Prefer;
    base.token_command = Some(String::from("printf tok-secret"));
    runtime::block_on(async {
        select_one(base.clone()).await.expect("token over TLS");
        let mut plain = base.clone();
        plain.ssl_mode = SslMode::Disable;
        let error = select_one(plain).await.expect_err("token without TLS");
        assert!(error.contains("SSL"), "{error}");
        let mut failing = base.clone();
        failing.token_command = Some(String::from("sh -c 'echo nope >&2; exit 3'"));
        let error = select_one(failing).await.expect_err("failing command");
        assert!(error.contains("nope"), "{error}");
        let mut ldap = base;
        ldap.auth = AuthMode::Ldap;
        ldap.token_command = None;
        ldap.password = Some(String::from("tok-secret"));
        select_one(ldap)
            .await
            .expect("ldap-style password over TLS");
    });
}

#[test]
#[ignore = "needs a TLS Postgres on CRYO_TLS_PG_PORT"]
fn minimum_tls13_is_verified_after_connecting() {
    let Some(mut base) = params() else {
        return;
    };
    base.password = std::env::var("CRYO_TLS_PG_PASSWORD").ok();
    base.tls13_required = true;
    runtime::block_on(async {
        let mut tls = base.clone();
        tls.ssl_mode = SslMode::Require;
        select_one(tls).await.expect("TLS 1.3 negotiated");
        let mut plain = base;
        plain.ssl_mode = SslMode::Disable;
        let error = select_one(plain).await.expect_err("plaintext refused");
        assert!(error.contains("TLS 1.3"), "{error}");
    });
}
