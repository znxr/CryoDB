use sqlx::{
    Executor, PgPool,
    postgres::{PgConnectOptions, PgPoolOptions, PgSslMode},
};

use super::{
    POOL_IDLE_TIMEOUT, POOL_MAX_CONNECTIONS, POOL_MAX_LIFETIME, STATEMENT_CACHE_CAPACITY,
    options::is_setting_name, tls,
};
use crate::{
    error::DbError,
    params::{ConnectParams, SslMode},
};

pub(crate) fn ssl_mode(mode: SslMode) -> PgSslMode {
    match mode {
        SslMode::Disable => PgSslMode::Disable,
        SslMode::Prefer => PgSslMode::Prefer,
        SslMode::Require => PgSslMode::Require,
        SslMode::VerifyCa => PgSslMode::VerifyCa,
        SslMode::VerifyFull => PgSslMode::VerifyFull,
    }
}

pub(crate) async fn options(params: &ConnectParams) -> Result<PgConnectOptions, DbError> {
    let mut options = PgConnectOptions::new_without_pgpass()
        .host(params.host_name())
        .port(params.effective_port().unwrap_or(5432))
        .ssl_mode(ssl_mode(params.ssl_mode))
        .statement_cache_capacity(STATEMENT_CACHE_CAPACITY);
    if let Some(dir) = params
        .tunnel_socket
        .as_deref()
        .and_then(|path| path.parent())
    {
        options = options.socket(dir);
    }
    if let Some(user) = params.user_name() {
        options = options.username(user);
    }
    if let Some(password) = params.secret() {
        options = options.password(password);
    }
    if let Some(database) = params.database_name() {
        options = options.database(database);
    }
    if let Some(name) = params
        .application_name
        .as_deref()
        .filter(|name| !name.is_empty())
    {
        options = options.application_name(name);
    }
    let files = tls::files(params).await?;
    if let Some(ca) = &files.ca {
        options = options.ssl_root_cert(ca);
    }
    if let (Some(cert), Some(key)) = (&files.cert, &files.key) {
        options = options.ssl_client_cert(cert).ssl_client_key(key);
    }
    let mut settings: Vec<(&str, &str)> = params
        .options
        .iter()
        .filter(|(key, _)| is_setting_name(key.trim()))
        .filter(|(key, _)| {
            !key.trim()
                .eq_ignore_ascii_case("standard_conforming_strings")
        })
        .map(|(key, value)| (key.trim(), value.as_str()))
        .collect();
    settings.push(("standard_conforming_strings", "on"));
    if let Some(zone) = params.timezone_name() {
        settings.push(("TimeZone", zone));
    }
    if params.read_only {
        settings.push(("default_transaction_read_only", "on"));
    }
    options = options.options(settings);
    Ok(options)
}

pub(crate) async fn connect(params: &ConnectParams) -> Result<PgPool, DbError> {
    let options = options(params).await?;
    let read_only = params.read_only;
    let startup = params.startup_statements();
    PgPoolOptions::new()
        .max_connections(POOL_MAX_CONNECTIONS)
        .min_connections(0)
        .acquire_timeout(params.connect_timeout)
        .idle_timeout(POOL_IDLE_TIMEOUT)
        .max_lifetime(POOL_MAX_LIFETIME)
        .after_connect(move |conn, _| {
            let startup = startup.clone();
            Box::pin(async move {
                for statement in startup {
                    conn.execute(sqlx::AssertSqlSafe(statement)).await?;
                }
                Ok(())
            })
        })
        .before_acquire(move |conn, _| {
            Box::pin(async move {
                if read_only {
                    conn.execute("SET default_transaction_read_only = on")
                        .await?;
                }
                Ok(true)
            })
        })
        .connect_with(options)
        .await
        .map_err(|error| DbError::connect(params.driver, &error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssl_modes_map_one_to_one() {
        assert!(matches!(ssl_mode(SslMode::Disable), PgSslMode::Disable));
        assert!(matches!(ssl_mode(SslMode::Prefer), PgSslMode::Prefer));
        assert!(matches!(ssl_mode(SslMode::Require), PgSslMode::Require));
        assert!(matches!(ssl_mode(SslMode::VerifyCa), PgSslMode::VerifyCa));
        assert!(matches!(
            ssl_mode(SslMode::VerifyFull),
            PgSslMode::VerifyFull
        ));
    }

    #[test]
    fn read_only_sessions_default_to_read_only_transactions() {
        runtime::block_on(async {
            let mut params = ConnectParams::new(domain::DriverKind::Postgres);
            params.read_only = true;
            params
                .options
                .push((String::from("search_path"), String::from("app")));
            params
                .options
                .push((String::from("bad key"), String::from("x")));
            params.options.push((
                String::from("standard_conforming_strings"),
                String::from("off"),
            ));
            let options = options(&params).await.ok();
            let rendered = options
                .as_ref()
                .and_then(|options| options.get_options())
                .unwrap_or_default()
                .to_owned();
            assert!(
                rendered.contains("default_transaction_read_only=on"),
                "{rendered}"
            );
            assert!(rendered.contains("search_path=app"), "{rendered}");
            assert!(!rendered.contains("bad"), "{rendered}");
            assert!(
                rendered.contains("standard_conforming_strings=on"),
                "{rendered}"
            );
            assert!(!rendered.contains("=off"), "{rendered}");
        });
    }
}
