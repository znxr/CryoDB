use std::{path::PathBuf, sync::Arc, time::Duration};

use db::{ConnectParams, SslMode as DbSslMode};
use domain::{
    AuthKind, ConnectionId, ConnectionProfile, DriverKind, Environment, ExecutionStatus,
    HistoryEntry, SavedQuery, SessionOptions, SshAuthKind, SshSettings, SslMode, SslSettings,
};
use storage::{
    ConnectionOptions, HistoryStatus, SavedQueryLibrary, SshConfig, SslConfig, StoredConnection,
};

use crate::{
    error::SessionError,
    time::{history_day, history_time_label, relative_time},
};

pub const SAVED_FOLDER_SEPARATOR: &str = " / ";
pub const DEFAULT_SAVED_FOLDER: &str = "Personal";
pub const SAVED_QUERY_OWNER: &str = "You";

pub fn profile_from_stored(stored: &StoredConnection) -> Option<ConnectionProfile> {
    let driver = DriverKind::from_slug(&stored.driver)?;
    Some(ConnectionProfile {
        name: stored.name.clone(),
        driver,
        environment: Environment::from_slug(&stored.environment)
            .unwrap_or(Environment::Development),
        host: stored.host.clone(),
        port: stored.port,
        user: stored.user.clone(),
        database: stored.database.clone(),
        file: stored.file.clone(),
        socket: stored.socket.clone(),
        url: stored.url.clone(),
        auth: AuthKind::from_slug(&stored.auth_method).unwrap_or_default(),
        ssl: ssl_settings(stored),
        ssh: SshSettings {
            enabled: stored.ssh.enabled,
            host: stored.ssh.host.clone(),
            port: stored.ssh.port,
            user: stored.ssh.user.clone(),
            auth: SshAuthKind::from_slug(&stored.ssh.auth).unwrap_or_default(),
            key_path: stored.ssh.key_path.clone(),
            jump_host: stored.ssh.jump_host.clone(),
        },
        options: SessionOptions {
            auto_commit: stored.options.auto_commit,
            confirm_destructive: stored.options.confirm_destructive,
            connect_timeout_secs: stored.options.connect_timeout_secs,
            query_timeout_secs: stored.options.query_timeout_secs,
            keepalive_secs: stored.options.keepalive_secs,
            row_limit: stored.options.row_limit,
            timezone: stored.options.timezone.clone(),
            charset: stored.options.charset.clone(),
            application_name: stored.options.application_name.clone(),
            startup_sql: stored.options.startup_sql.clone(),
            token_command: stored.options.token_command.clone(),
        },
        params: stored.params.clone(),
        color: stored.color.clone(),
        group: stored.group.clone(),
        tags: stored.tags.clone(),
        favorite: stored.favorite,
        last_used: stored.last_used,
        read_only: stored.read_only,
    })
}

fn ssl_settings(stored: &StoredConnection) -> SslSettings {
    let mut ssl = SslSettings {
        mode: SslMode::from_slug(&stored.ssl.mode).unwrap_or_default(),
        ca: stored.ssl.ca.clone(),
        cert: stored.ssl.cert.clone(),
        key: stored.ssl.key.clone(),
        tls_min: stored.ssl.tls_min.clone(),
    };
    if !stored.url.trim().is_empty()
        && let Ok(url) = ConnectParams::from_url(&stored.url)
    {
        if ssl.mode == SslMode::Prefer
            && let Some(mode) = SslMode::ALL
                .into_iter()
                .find(|mode| db_ssl_mode(*mode) == url.ssl_mode)
        {
            ssl.mode = mode;
        }
        for (path, from_url) in [
            (&mut ssl.ca, url.ssl_ca),
            (&mut ssl.cert, url.ssl_cert),
            (&mut ssl.key, url.ssl_key),
        ] {
            if path.trim().is_empty()
                && let Some(from_url) = from_url
            {
                *path = from_url.display().to_string();
            }
        }
    }
    ssl
}

pub fn stored_from_profile(id: ConnectionId, profile: &ConnectionProfile) -> StoredConnection {
    StoredConnection {
        id: id.0,
        name: profile.name.trim().to_string(),
        driver: profile.driver.slug().to_string(),
        host: profile.host.trim().to_string(),
        port: profile.port,
        user: profile.user.trim().to_string(),
        database: profile.database.trim().to_string(),
        file: profile.file.trim().to_string(),
        socket: profile.socket.trim().to_string(),
        url: profile.url.trim().to_string(),
        auth_method: profile.auth.slug().to_string(),
        environment: profile.environment.slug().to_string(),
        color: profile.color.clone(),
        group: profile.group.clone(),
        tags: profile.tags.clone(),
        favorite: profile.favorite,
        last_used: profile.last_used,
        read_only: profile.read_only,
        ssl: SslConfig {
            mode: profile.ssl.mode.slug().to_string(),
            ca: profile.ssl.ca.clone(),
            cert: profile.ssl.cert.clone(),
            key: profile.ssl.key.clone(),
            tls_min: profile.ssl.tls_min.clone(),
        },
        ssh: SshConfig {
            enabled: profile.ssh.enabled,
            host: profile.ssh.host.clone(),
            port: profile.ssh.port,
            user: profile.ssh.user.clone(),
            auth: profile.ssh.auth.slug().to_string(),
            key_path: profile.ssh.key_path.clone(),
            jump_host: profile.ssh.jump_host.clone(),
        },
        options: ConnectionOptions {
            auto_commit: profile.options.auto_commit,
            confirm_destructive: profile.options.confirm_destructive,
            connect_timeout_secs: profile.options.connect_timeout_secs,
            query_timeout_secs: profile.options.query_timeout_secs,
            keepalive_secs: profile.options.keepalive_secs,
            row_limit: profile.options.row_limit,
            timezone: profile.options.timezone.clone(),
            charset: profile.options.charset.clone(),
            application_name: profile.options.application_name.clone(),
            startup_sql: profile.options.startup_sql.clone(),
            token_command: profile.options.token_command.clone(),
        },
        params: profile.params.clone(),
    }
}

const fn db_ssl_mode(mode: SslMode) -> DbSslMode {
    match mode {
        SslMode::Disable => DbSslMode::Disable,
        SslMode::Prefer => DbSslMode::Prefer,
        SslMode::Require => DbSslMode::Require,
        SslMode::VerifyCa => DbSslMode::VerifyCa,
        SslMode::VerifyFull => DbSslMode::VerifyFull,
    }
}

fn expand_home(path: &str) -> PathBuf {
    let path = path.trim();
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(path)
}

fn optional_path(path: &str) -> Option<PathBuf> {
    (!path.trim().is_empty()).then(|| expand_home(path))
}

fn non_empty(value: &str) -> Option<String> {
    Some(value.trim())
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn local_timezone() -> Option<String> {
    if let Ok(zone) = std::env::var("TZ") {
        let zone = zone.trim_start_matches(':').trim();
        if !zone.is_empty() && !zone.starts_with('/') {
            return Some(zone.to_string());
        }
    }
    let target = std::fs::read_link("/etc/localtime").ok()?;
    let target = target.to_string_lossy();
    let (_, zone) = target.split_once("zoneinfo/")?;
    non_empty(zone)
}

pub fn connect_params(
    profile: &ConnectionProfile,
    read_only: bool,
    default_timeout: Duration,
) -> Result<ConnectParams, SessionError> {
    if !db::is_supported(profile.driver) {
        return Err(SessionError::Unsupported(format!(
            "{} connections are not supported yet.",
            profile.driver.name()
        )));
    }
    let mut params = if !profile.url.trim().is_empty() && !profile.is_file_based() {
        let mut params = ConnectParams::from_url(profile.url.trim())?;
        params.driver = profile.driver;
        params
    } else {
        let mut params = ConnectParams::new(profile.driver);
        if profile.is_file_based() {
            params.file = Some(expand_home(&profile.file));
        } else {
            params.host = match (profile.socket.trim(), profile.driver) {
                (socket, DriverKind::Postgres | DriverKind::CockroachDb) if !socket.is_empty() => {
                    socket.to_string()
                }
                _ => profile.host_or_default().to_string(),
            };
            params.port = profile.port;
            params.user = profile.user_name().map(str::to_string);
            params.database = profile.database_name().map(str::to_string);
        }
        params
    };
    if !profile.is_file_based() {
        params.ssl_mode = db_ssl_mode(profile.ssl.mode);
        params.ssl_ca = optional_path(&profile.ssl.ca);
        params.ssl_cert = optional_path(&profile.ssl.cert);
        params.ssl_key = optional_path(&profile.ssl.key);
        params.tls13_required = profile.ssl.mode != SslMode::Disable
            && profile.ssl.tls_min.as_deref() == Some("1.3")
            && db::verifies_tls_version(profile.driver);
    }
    params.read_only = read_only;
    params.connect_timeout = profile
        .options
        .connect_timeout_secs
        .filter(|secs| *secs > 0)
        .map(|secs| Duration::from_secs(u64::from(secs)))
        .unwrap_or(default_timeout);
    if let Some(name) = profile
        .options
        .application_name
        .as_deref()
        .and_then(non_empty)
    {
        params.application_name = Some(name);
    }
    params.options.extend(
        profile
            .params
            .iter()
            .filter(|(key, _)| !key.trim().is_empty())
            .cloned(),
    );
    if profile.ssh.enabled && !profile.is_file_based() {
        params.ssh = Some(db::tunnel::SshParams {
            host: profile.ssh.host.trim().to_string(),
            port: profile.ssh.port,
            user: profile.ssh.user.trim().to_string(),
            auth: match profile.ssh.auth {
                domain::SshAuthKind::Password => db::tunnel::SshAuth::Password,
                domain::SshAuthKind::Key => db::tunnel::SshAuth::Key,
                domain::SshAuthKind::Agent => db::tunnel::SshAuth::Agent,
            },
            key_path: optional_path(&profile.ssh.key_path),
            jump_host: profile.ssh.jump_host.as_deref().and_then(non_empty),
            secret: None,
            use_agent: true,
            known_hosts_file: None,
        });
    }
    params.auth = match profile.auth {
        AuthKind::Password => db::auth::AuthMode::Password,
        AuthKind::NoAuth => db::auth::AuthMode::None,
        AuthKind::CloudToken => db::auth::AuthMode::Token,
        AuthKind::Ldap => db::auth::AuthMode::Ldap,
        AuthKind::Certificate => db::auth::AuthMode::Certificate,
        AuthKind::Kerberos | AuthKind::Windows => {
            return Err(SessionError::Unsupported(String::from(
                "Kerberos and Windows integrated sign-in are not available yet. Use another authentication method.",
            )));
        }
    };
    params.token_command = profile.options.token_command.as_deref().and_then(non_empty);
    params.startup_sql = profile.options.startup_sql.as_deref().and_then(non_empty);
    params.timezone = profile
        .options
        .timezone
        .as_deref()
        .and_then(non_empty)
        .and_then(|zone| {
            if zone == "Local time" {
                local_timezone()
            } else {
                Some(zone)
            }
        });
    if let Some(charset) = profile.options.charset.as_deref().and_then(non_empty)
        && matches!(profile.driver, DriverKind::MySql | DriverKind::MariaDb)
        && !params
            .options
            .iter()
            .any(|(key, _)| key.trim().eq_ignore_ascii_case("charset"))
    {
        params.options.push((String::from("charset"), charset));
    }
    Ok(params)
}

pub fn needs_password(profile: &ConnectionProfile) -> bool {
    !profile.is_file_based()
        && profile.auth.uses_password()
        && !(profile.auth == AuthKind::CloudToken
            && profile
                .options
                .token_command
                .as_deref()
                .is_some_and(|command| !command.trim().is_empty()))
}

pub const fn status_from_storage(status: HistoryStatus) -> ExecutionStatus {
    match status {
        HistoryStatus::Success => ExecutionStatus::Success,
        HistoryStatus::Failed => ExecutionStatus::Failed,
        HistoryStatus::Cancelled => ExecutionStatus::Cancelled,
    }
}

pub const fn status_to_storage(status: ExecutionStatus) -> HistoryStatus {
    match status {
        ExecutionStatus::Success => HistoryStatus::Success,
        ExecutionStatus::Failed => HistoryStatus::Failed,
        ExecutionStatus::Cancelled => HistoryStatus::Cancelled,
    }
}

pub fn history_entry(entry: &storage::HistoryEntry, now: i64) -> HistoryEntry {
    HistoryEntry {
        id: entry.id,
        connection: ConnectionId(entry.connection_id),
        statement: entry.statement.as_str().into(),
        time: history_time_label(entry.started_at, now),
        day: history_day(entry.started_at, now),
        started_at: entry.started_at,
        database: entry.database.as_deref().map(Arc::from),
        duration_ms: u32::try_from(entry.duration_ms).unwrap_or(u32::MAX),
        rows: entry.rows,
        status: status_from_storage(entry.status),
        error: entry.error.as_deref().map(Arc::from),
    }
}

pub fn saved_query(
    library: &SavedQueryLibrary,
    query: &storage::SavedQuery,
    now: i64,
) -> SavedQuery {
    let folder = query
        .folder_id
        .map(|id| library.folder_path(id))
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| String::from(DEFAULT_SAVED_FOLDER));
    SavedQuery {
        id: query.id,
        folder: folder.into(),
        name: query.name.as_str().into(),
        description: query.description.as_str().into(),
        statement: query.statement.as_str().into(),
        connection: query.connection_id.map(ConnectionId),
        tags: query
            .tags
            .iter()
            .map(|tag| Arc::from(tag.as_str()))
            .collect(),
        shared: false,
        starred: query.starred,
        owner: SAVED_QUERY_OWNER.into(),
        updated: relative_time(query.updated_at, now),
        updated_at: query.updated_at,
    }
}

pub fn ensure_folder_path(library: &mut SavedQueryLibrary, path: &str, now: i64) -> Option<u32> {
    let mut parent = None;
    for name in path
        .split(SAVED_FOLDER_SEPARATOR)
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        parent = Some(library.ensure_folder(name, parent, now));
    }
    parent
}

pub fn apply_saved_query(
    library: &mut SavedQueryLibrary,
    target: &mut storage::SavedQuery,
    query: &SavedQuery,
    now: i64,
) {
    target.name = query.name.to_string();
    target.description = query.description.to_string();
    target.statement = query.statement.to_string();
    target.folder_id = ensure_folder_path(library, &query.folder, now);
    target.connection_id = query.connection.map(|id| id.0);
    target.tags = query.tags.iter().map(ToString::to_string).collect();
    target.starred = query.starred;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_connection_roundtrips_through_profile() {
        let mut stored = StoredConnection::new("Billing", storage::drivers::MYSQL);
        stored.id = 7;
        stored.host = "db.internal".into();
        stored.port = Some(3307);
        stored.user = "app".into();
        stored.database = "billing".into();
        stored.environment = storage::environments::STAGING.into();
        stored.ssl.mode = "verify-full".into();
        stored.ssh.enabled = true;
        stored.ssh.host = "bastion".into();
        stored.options.row_limit = Some(200);
        stored.params = vec![("charset".into(), "utf8mb4".into())];
        stored.favorite = true;
        stored.last_used = Some(42);
        stored.read_only = true;
        let profile = profile_from_stored(&stored).unwrap();
        assert_eq!(profile.driver, DriverKind::MySql);
        assert_eq!(profile.environment, Environment::Staging);
        assert_eq!(profile.ssl.mode, SslMode::VerifyFull);
        assert_eq!(profile.endpoint(), "db.internal:3307");
        assert_eq!(stored_from_profile(ConnectionId(7), &profile), stored);
    }

    #[test]
    fn a_saved_url_keeps_its_tls_settings() {
        let mut stored = StoredConnection::new("prod", storage::drivers::POSTGRES);
        stored.url =
            "postgres://app@db.example.com/app?sslmode=verify-full&sslrootcert=/ca.pem".into();
        let params = |stored: &StoredConnection| {
            let profile = profile_from_stored(stored).unwrap();
            connect_params(&profile, false, Duration::from_secs(1)).unwrap()
        };
        assert_eq!(params(&stored).ssl_mode, DbSslMode::VerifyFull);
        assert_eq!(params(&stored).ssl_ca, Some(PathBuf::from("/ca.pem")));
        stored.ssl.mode = "require".into();
        assert_eq!(params(&stored).ssl_mode, DbSslMode::Require);
        let mut cache = StoredConnection::new("cache", storage::drivers::REDIS);
        cache.url = "rediss://cache.example.com:6380".into();
        assert_eq!(params(&cache).ssl_mode, DbSslMode::Require);
    }

    #[test]
    fn unknown_driver_is_rejected() {
        let stored = StoredConnection::new("x", "teradata");
        assert!(profile_from_stored(&stored).is_none());
    }

    #[test]
    fn params_follow_profile() {
        let mut profile = ConnectionProfile::new("pg", DriverKind::Postgres);
        profile.host = "db".into();
        profile.user = "me".into();
        profile.database = "app".into();
        profile.ssl.mode = SslMode::Require;
        profile.options.connect_timeout_secs = Some(3);
        let params = connect_params(&profile, true, Duration::from_secs(10)).unwrap();
        assert_eq!(params.endpoint(), "db:5432");
        assert_eq!(params.user.as_deref(), Some("me"));
        assert_eq!(params.database.as_deref(), Some("app"));
        assert!(params.read_only);
        assert_eq!(params.ssl_mode, DbSslMode::Require);
        assert_eq!(params.connect_timeout, Duration::from_secs(3));

        profile.ssh.enabled = true;
        profile.ssh.host = String::from("bastion");
        let tunneled = connect_params(&profile, false, Duration::from_secs(1)).unwrap();
        assert_eq!(
            tunneled.ssh.as_ref().map(|ssh| ssh.host.as_str()),
            Some("bastion")
        );

        let oracle = ConnectionProfile::new("o", DriverKind::Oracle);
        assert_eq!(
            connect_params(&oracle, false, Duration::from_secs(1)).is_err(),
            !db::is_supported(DriverKind::Oracle)
        );

        let mut sqlite = ConnectionProfile::new("s", DriverKind::Sqlite);
        sqlite.file = "/tmp/x.sqlite".into();
        let params = connect_params(&sqlite, false, Duration::from_secs(1)).unwrap();
        assert_eq!(params.file, Some(PathBuf::from("/tmp/x.sqlite")));
        assert!(!needs_password(&sqlite));
    }

    #[test]
    fn folder_paths_nest() {
        let mut library = SavedQueryLibrary::default();
        let leaf = ensure_folder_path(&mut library, "Team / Reports", 1).unwrap();
        assert_eq!(library.folder_path(leaf), "Team / Reports");
        assert_eq!(
            ensure_folder_path(&mut library, "Team / Reports", 2),
            Some(leaf)
        );
        assert_eq!(ensure_folder_path(&mut library, "  ", 2), None);
    }
}
