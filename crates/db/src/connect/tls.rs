use std::{
    net::IpAddr,
    path::{Path, PathBuf},
};

use crate::{
    error::DbError,
    params::{ConnectParams, SslMode},
};

pub(crate) struct TlsFiles {
    pub(crate) ca: Option<PathBuf>,
    pub(crate) cert: Option<PathBuf>,
    pub(crate) key: Option<PathBuf>,
}

async fn checked(path: Option<&Path>, label: &str) -> Result<Option<PathBuf>, DbError> {
    let Some(path) = path.filter(|path| !path.as_os_str().is_empty()) else {
        return Ok(None);
    };
    let metadata = tokio::fs::metadata(path).await.map_err(|error| {
        DbError::InvalidConfig(if error.kind() == std::io::ErrorKind::NotFound {
            format!("{label} file could not be found: {}", path.display())
        } else {
            format!(
                "Could not access {label} file `{}`: {error}",
                path.display()
            )
        })
    })?;
    if !metadata.is_file() {
        return Err(DbError::InvalidConfig(format!(
            "{label} path must point to a file: {}",
            path.display()
        )));
    }
    Ok(Some(path.to_path_buf()))
}

pub(crate) async fn files(params: &ConnectParams) -> Result<TlsFiles, DbError> {
    let driver = params.driver.name();
    let ca = checked(
        params.ssl_ca.as_deref(),
        &format!("{driver} CA certificate"),
    )
    .await?;
    if params.ssl_mode == SslMode::VerifyCa && ca.is_none() {
        return Err(DbError::InvalidConfig(String::from(
            "verify-ca needs a CA certificate file. Use verify-full to trust the public certificate authorities instead.",
        )));
    }
    let cert = checked(
        params.ssl_cert.as_deref(),
        &format!("{driver} client certificate"),
    )
    .await?;
    let key = checked(params.ssl_key.as_deref(), &format!("{driver} client key")).await?;
    if cert.is_some() != key.is_some() {
        return Err(DbError::InvalidConfig(format!(
            "{driver} client certificate and client key paths must be provided together."
        )));
    }
    Ok(TlsFiles { ca, cert, key })
}

pub(crate) fn is_local_host(host: &str) -> bool {
    let host = host.trim().trim_matches(['[', ']']);
    host.is_empty()
        || host.eq_ignore_ascii_case("localhost")
        || host.starts_with('/')
        || host
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

pub(crate) fn mysql_effective_mode(params: &ConnectParams) -> SslMode {
    if params.ssl_mode == SslMode::Prefer && !is_local_host(&params.host) {
        SslMode::Require
    } else {
        params.ssl_mode
    }
}

#[cfg(test)]
mod tests {
    use domain::DriverKind;

    use super::*;

    #[test]
    fn mysql_prefer_requires_tls_for_remote_hosts() {
        let mut params = ConnectParams::new(DriverKind::MySql);
        params.host = String::from("127.0.0.1");
        assert_eq!(mysql_effective_mode(&params), SslMode::Prefer);
        params.host = String::from("db.example.com");
        assert_eq!(mysql_effective_mode(&params), SslMode::Require);
        params.ssl_mode = SslMode::Disable;
        assert_eq!(mysql_effective_mode(&params), SslMode::Disable);
        assert!(is_local_host("[::1]"));
    }

    #[test]
    fn only_verify_ca_needs_a_ca_file() {
        runtime::block_on(async {
            let mut params = ConnectParams::new(DriverKind::Postgres);
            params.ssl_mode = SslMode::VerifyFull;
            assert!(files(&params).await.is_ok_and(|files| files.ca.is_none()));
            params.ssl_mode = SslMode::VerifyCa;
            let error = files(&params).await.err().map(|error| error.to_string());
            assert!(error.is_some_and(|message| message.contains("needs a CA certificate file")));
            params.ssl_ca = Some(PathBuf::from("/nonexistent/cryo-ca.pem"));
            let error = files(&params).await.err().map(|error| error.to_string());
            assert!(error.is_some_and(|message| message.contains("could not be found")));
        });
    }

    #[test]
    fn client_certificates_come_in_pairs() {
        runtime::block_on(async {
            let mut params = ConnectParams::new(DriverKind::Postgres);
            let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
            params.ssl_cert = Some(manifest);
            let error = files(&params).await.err().map(|error| error.to_string());
            assert!(error.is_some_and(|message| message.contains("provided together")));
        });
    }
}
