use sqlx::{
    Executor, MySqlPool,
    mysql::{MySqlConnectOptions, MySqlPoolOptions, MySqlSslMode},
};

use super::{
    POOL_IDLE_TIMEOUT, POOL_MAX_CONNECTIONS, POOL_MAX_LIFETIME, STATEMENT_CACHE_CAPACITY,
    options::mysql_session_statement, tls,
};
use crate::{
    error::DbError,
    params::{ConnectParams, SslMode},
};

const READ_ONLY_SESSION: &str = "SET SESSION TRANSACTION READ ONLY";

pub(crate) fn ssl_mode(mode: SslMode) -> MySqlSslMode {
    match mode {
        SslMode::Disable => MySqlSslMode::Disabled,
        SslMode::Prefer => MySqlSslMode::Preferred,
        SslMode::Require => MySqlSslMode::Required,
        SslMode::VerifyCa => MySqlSslMode::VerifyCa,
        SslMode::VerifyFull => MySqlSslMode::VerifyIdentity,
    }
}

async fn options(params: &ConnectParams) -> Result<(MySqlConnectOptions, Vec<String>), DbError> {
    let mut options = MySqlConnectOptions::new()
        .host(params.host_name())
        .port(params.effective_port().unwrap_or(3306))
        .ssl_mode(ssl_mode(tls::mysql_effective_mode(params)))
        .statement_cache_capacity(STATEMENT_CACHE_CAPACITY)
        .timezone(None);
    if let Some(path) = params.tunnel_socket.as_deref() {
        options = options.socket(path);
    }
    if let Some(user) = params.user_name() {
        options = options.username(user);
    }
    if matches!(
        params.auth,
        crate::auth::AuthMode::Token | crate::auth::AuthMode::Ldap
    ) {
        options = options.enable_cleartext_plugin(true);
    }
    if let Some(password) = params.secret() {
        options = options.password(password);
    }
    if let Some(database) = params.database_name() {
        options = options.database(database);
    }
    let files = tls::files(params).await?;
    if let Some(ca) = &files.ca {
        options = options.ssl_ca(ca);
    }
    if let (Some(cert), Some(key)) = (&files.cert, &files.key) {
        options = options.ssl_client_cert(cert).ssl_client_key(key);
    }
    let mut session = Vec::new();
    for (key, value) in &params.options {
        match key.trim().to_ascii_lowercase().as_str() {
            name @ ("charset" | "collation") => {
                let value = value.trim();
                let plain = !value.is_empty()
                    && value.len() <= 64
                    && value
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
                if !plain {
                    return Err(DbError::InvalidConfig(format!(
                        "The {name} option can only have letters, digits and underscores."
                    )));
                }
                options = if name == "charset" {
                    options.charset(value)
                } else {
                    options.collation(value)
                };
            }
            _ => session.extend(mysql_session_statement(key, value)),
        }
    }
    if let Some(zone) = params.timezone_name() {
        let zone = if zone.eq_ignore_ascii_case("utc") {
            "+00:00"
        } else {
            zone
        };
        session.push(format!(
            "SET time_zone = '{}'",
            zone.replace('\\', "").replace('\'', "''")
        ));
    }
    if params.read_only {
        session.push(String::from(READ_ONLY_SESSION));
    }
    session.extend(params.startup_statements());
    Ok((options, session))
}

pub(crate) async fn connect(params: &ConnectParams) -> Result<MySqlPool, DbError> {
    let (options, session) = options(params).await?;
    let read_only = params.read_only;
    MySqlPoolOptions::new()
        .max_connections(POOL_MAX_CONNECTIONS)
        .min_connections(0)
        .acquire_timeout(params.connect_timeout)
        .idle_timeout(POOL_IDLE_TIMEOUT)
        .max_lifetime(POOL_MAX_LIFETIME)
        .after_connect(move |conn, _| {
            let session = session.clone();
            Box::pin(async move {
                for statement in session {
                    conn.execute(sqlx::AssertSqlSafe(statement)).await?;
                }
                Ok(())
            })
        })
        .before_acquire(move |conn, _| {
            Box::pin(async move {
                if read_only {
                    conn.execute(READ_ONLY_SESSION).await?;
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
        assert!(matches!(ssl_mode(SslMode::Disable), MySqlSslMode::Disabled));
        assert!(matches!(ssl_mode(SslMode::Prefer), MySqlSslMode::Preferred));
        assert!(matches!(ssl_mode(SslMode::Require), MySqlSslMode::Required));
        assert!(matches!(
            ssl_mode(SslMode::VerifyCa),
            MySqlSslMode::VerifyCa
        ));
        assert!(matches!(
            ssl_mode(SslMode::VerifyFull),
            MySqlSslMode::VerifyIdentity
        ));
    }

    #[test]
    fn read_only_and_custom_options_become_session_statements() {
        runtime::block_on(async {
            let mut params = ConnectParams::new(domain::DriverKind::MariaDb);
            params.read_only = true;
            params
                .options
                .push((String::from("charset"), String::from("utf8mb4")));
            params
                .options
                .push((String::from("sql_mode"), String::from("ANSI")));
            let session = options(&params)
                .await
                .map(|(_, session)| session)
                .unwrap_or_default();
            assert_eq!(
                session,
                [
                    String::from("SET SESSION sql_mode = 'ANSI'"),
                    String::from(READ_ONLY_SESSION)
                ]
            );
        });
    }
}
