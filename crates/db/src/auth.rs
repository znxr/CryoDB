use std::{process::Stdio, time::Duration};

use domain::DriverKind;
use tokio::process::Command;

use crate::{
    error::DbError,
    params::{ConnectParams, SslMode},
};

const TOKEN_TIMEOUT: Duration = Duration::from_secs(30);
const TOKEN_LIMIT: usize = 64 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum AuthMode {
    #[default]
    Password,
    None,
    Token,
    Ldap,
    Certificate,
}

fn uses_tls(driver: DriverKind) -> bool {
    matches!(
        driver,
        DriverKind::Postgres
            | DriverKind::CockroachDb
            | DriverKind::MySql
            | DriverKind::MariaDb
            | DriverKind::SqlServer
            | DriverKind::ClickHouse
    )
}

pub fn split_command(command: &str) -> Result<Vec<String>, DbError> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    let mut chars = command.chars().peekable();
    while let Some(ch) = chars.next() {
        match (quote, ch) {
            (Some(open), ch) if ch == open => quote = None,
            (Some('"'), '\\') => match chars.next() {
                Some(next) => current.push(next),
                None => current.push('\\'),
            },
            (Some(_), ch) => current.push(ch),
            (None, '\'' | '"') => {
                quote = Some(ch);
                started = true;
            }
            (None, '\\') => {
                if let Some(next) = chars.next() {
                    current.push(next);
                    started = true;
                }
            }
            (None, ch) if ch.is_whitespace() => {
                if started || !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            (None, ch) => current.push(ch),
        }
    }
    if quote.is_some() {
        return Err(DbError::InvalidConfig(String::from(
            "The token command has an unclosed quote.",
        )));
    }
    if started || !current.is_empty() {
        args.push(current);
    }
    Ok(args)
}

fn expand(arg: &str, params: &ConnectParams) -> String {
    let port = params
        .effective_port()
        .map(|port| port.to_string())
        .unwrap_or_default();
    arg.replace("{host}", params.host_name())
        .replace("{port}", &port)
        .replace("{user}", params.user_name().unwrap_or_default())
        .replace("{database}", params.database_name().unwrap_or_default())
}

pub async fn run_token_command(command: &str, params: &ConnectParams) -> Result<String, DbError> {
    let args: Vec<String> = split_command(command)?
        .iter()
        .map(|arg| expand(arg, params))
        .collect();
    let Some((program, rest)) = args.split_first() else {
        return Err(DbError::InvalidConfig(String::from(
            "The token command is empty.",
        )));
    };
    let child = Command::new(program)
        .args(rest)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| {
            DbError::InvalidConfig(format!(
                "Could not run the token command {program}: {error}"
            ))
        })?;
    let output = match tokio::time::timeout(TOKEN_TIMEOUT, child.wait_with_output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => {
            return Err(DbError::InvalidConfig(format!(
                "The token command failed: {error}"
            )));
        }
        Err(_) => {
            return Err(DbError::InvalidConfig(String::from(
                "The token command did not finish within 30 seconds.",
            )));
        }
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr
            .lines()
            .map(str::trim)
            .rev()
            .find(|line| !line.is_empty())
            .unwrap_or("no error output");
        return Err(DbError::InvalidConfig(format!(
            "The token command exited with {}: {detail}",
            output.status
        )));
    }
    if output.stdout.len() > TOKEN_LIMIT {
        return Err(DbError::InvalidConfig(String::from(
            "The token command printed more than 64 KB.",
        )));
    }
    let token = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if token.is_empty() {
        return Err(DbError::InvalidConfig(String::from(
            "The token command printed nothing.",
        )));
    }
    Ok(token)
}

fn require_tls(params: &mut ConnectParams, what: &str) -> Result<(), DbError> {
    if !uses_tls(params.driver) {
        return Ok(());
    }
    match params.ssl_mode {
        SslMode::Disable => Err(DbError::InvalidConfig(format!(
            "{what} needs SSL/TLS. Turn on SSL for this connection."
        ))),
        SslMode::Prefer => {
            params.ssl_mode = SslMode::Require;
            Ok(())
        }
        _ => Ok(()),
    }
}

pub(crate) async fn prepare(params: &mut ConnectParams) -> Result<(), DbError> {
    match params.auth {
        AuthMode::Password => Ok(()),
        AuthMode::None => {
            params.password = None;
            Ok(())
        }
        AuthMode::Certificate if params.driver == DriverKind::MongoDb => {
            params.password = None;
            if params.ssl_cert.is_none() {
                return Err(DbError::InvalidConfig(String::from(
                    "Choose the client certificate under SSL/TLS (one PEM file with the certificate and its key).",
                )));
            }
            match params.ssl_mode {
                SslMode::Disable => Err(DbError::InvalidConfig(String::from(
                    "X.509 authentication needs TLS. Turn on SSL for this connection.",
                ))),
                SslMode::Prefer => {
                    params.ssl_mode = SslMode::VerifyFull;
                    Ok(())
                }
                _ => Ok(()),
            }
        }
        AuthMode::Certificate => {
            params.password = None;
            if uses_tls(params.driver) && (params.ssl_cert.is_none() || params.ssl_key.is_none()) {
                return Err(DbError::InvalidConfig(String::from(
                    "Choose the client certificate and key under SSL/TLS.",
                )));
            }
            require_tls(params, "Certificate authentication")
        }
        AuthMode::Ldap => require_tls(params, "LDAP authentication"),
        AuthMode::Token => {
            require_tls(params, "Token authentication")?;
            if let Some(command) = params
                .token_command
                .clone()
                .filter(|command| !command.trim().is_empty())
            {
                params.password = Some(run_token_command(&command, params).await?);
            }
            if params.secret().is_none() {
                return Err(DbError::InvalidConfig(String::from(
                    "Enter a token or a command that prints one.",
                )));
            }
            if params.driver == DriverKind::SqlServer
                && let Some(token) = params.password.take()
            {
                params
                    .options
                    .retain(|(key, _)| !key.eq_ignore_ascii_case("access_token"));
                params.options.push((String::from("access_token"), token));
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_commands_without_a_shell() {
        assert_eq!(
            split_command(r#"aws rds generate-db-auth-token --hostname {host} --region "us east""#)
                .unwrap(),
            vec![
                "aws",
                "rds",
                "generate-db-auth-token",
                "--hostname",
                "{host}",
                "--region",
                "us east"
            ]
        );
        assert_eq!(
            split_command("az account get-access-token --query 'a b' -o tsv").unwrap(),
            vec![
                "az",
                "account",
                "get-access-token",
                "--query",
                "a b",
                "-o",
                "tsv"
            ]
        );
        assert_eq!(split_command("echo ''").unwrap(), vec!["echo", ""]);
        assert!(split_command("echo 'open").is_err());
        assert_eq!(
            split_command("echo $(rm -rf ~); ls").unwrap(),
            vec!["echo", "$(rm", "-rf", "~);", "ls"]
        );
    }

    #[test]
    fn placeholders_cannot_add_arguments() {
        let mut params = ConnectParams::new(DriverKind::Postgres);
        params.host = String::from("db.example.com --evil");
        let args: Vec<String> = split_command("tool --hostname {host}")
            .unwrap()
            .iter()
            .map(|arg| expand(arg, &params))
            .collect();
        assert_eq!(args, vec!["tool", "--hostname", "db.example.com --evil"]);
    }

    #[test]
    fn token_and_ldap_require_tls() {
        runtime_block(async {
            let mut params = ConnectParams::new(DriverKind::Postgres);
            params.auth = AuthMode::Ldap;
            params.ssl_mode = SslMode::Disable;
            assert!(prepare(&mut params).await.is_err());
            params.ssl_mode = SslMode::Prefer;
            assert!(prepare(&mut params).await.is_ok());
            assert_eq!(params.ssl_mode, SslMode::Require);

            let mut params = ConnectParams::new(DriverKind::MySql);
            params.auth = AuthMode::Token;
            params.ssl_mode = SslMode::Require;
            params.token_command = Some(String::from("echo token-123"));
            prepare(&mut params).await.unwrap();
            assert_eq!(params.password.as_deref(), Some("token-123"));

            let mut params = ConnectParams::new(DriverKind::SqlServer);
            params.auth = AuthMode::Token;
            params.ssl_mode = SslMode::Require;
            params.password = Some(String::from("entra"));
            prepare(&mut params).await.unwrap();
            assert!(params.password.is_none());
            assert!(
                params
                    .options
                    .iter()
                    .any(|(key, value)| key == "access_token" && value == "entra")
            );
        });
    }

    fn runtime_block<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
            .block_on(future)
    }
}
