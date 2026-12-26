use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
};

use domain::DriverKind;
use tokio::{io::AsyncReadExt, process::Command};

use crate::{
    cancel::CancelToken,
    error::DbError,
    params::{ConnectParams, SslMode},
    tunnel::Tunnel,
};

const STDERR_TAIL: usize = 32 * 1024;
const LOOPBACK: &str = "127.0.0.1";

pub struct ToolTarget {
    pub driver: DriverKind,
    pub host: String,
    pub port: u16,
    pub tunneled: bool,
    pub user: Option<String>,
    pub password: Option<String>,
    pub database: Option<String>,
    pub ssl_mode: SslMode,
    pub ssl_ca: Option<PathBuf>,
    pub ssl_cert: Option<PathBuf>,
    pub ssl_key: Option<PathBuf>,
    pub connect_timeout_secs: u64,
    _tunnel: Option<Tunnel>,
}

impl ToolTarget {
    #[cfg(test)]
    fn plain(driver: DriverKind) -> Self {
        Self {
            driver,
            host: String::from("db.internal"),
            port: 5432,
            tunneled: false,
            user: Some(String::from("ada")),
            password: Some(String::from("s3cret")),
            database: Some(String::from("shop")),
            ssl_mode: SslMode::Prefer,
            ssl_ca: None,
            ssl_cert: None,
            ssl_key: None,
            connect_timeout_secs: 10,
            _tunnel: None,
        }
    }
}

pub async fn tool_target(mut params: ConnectParams) -> Result<ToolTarget, DbError> {
    crate::auth::prepare(&mut params).await?;
    let host = params.host_name().to_string();
    let Some(port) = params.effective_port() else {
        return Err(DbError::InvalidConfig(String::from(
            "Set the database port to back up this connection.",
        )));
    };
    let (tunnel, port) = match params.ssh.take() {
        Some(ssh) => {
            let tunnel =
                crate::tunnel::open(&ssh, &host, port, params.connect_timeout, None).await?;
            let local = tunnel.local_port;
            (Some(tunnel), local)
        }
        None => (None, port),
    };
    Ok(ToolTarget {
        driver: params.driver,
        host,
        port,
        tunneled: tunnel.is_some(),
        user: params.user_name().map(str::to_string),
        password: params.secret().map(str::to_string),
        database: params.database_name().map(str::to_string),
        ssl_mode: params.ssl_mode,
        ssl_ca: params.ssl_ca.clone(),
        ssl_cert: params.ssl_cert.clone(),
        ssl_key: params.ssl_key.clone(),
        connect_timeout_secs: params.connect_timeout.as_secs().max(1),
        _tunnel: tunnel,
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DumpFormat {
    Archive,
    Sql,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DumpScope {
    Everything,
    SchemaOnly,
    DataOnly,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct RestoreOptions {
    pub clean: bool,
    pub keep_owners: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ToolSpec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub env: Vec<(String, String)>,
    pub option_file: Option<String>,
}

pub fn dump_tools(driver: DriverKind) -> &'static [&'static str] {
    match driver {
        DriverKind::Postgres => &["pg_dump"],
        DriverKind::MariaDb => &["mariadb-dump", "mysqldump"],
        DriverKind::MySql => &["mysqldump", "mariadb-dump"],
        _ => &[],
    }
}

pub fn restore_tools(driver: DriverKind) -> &'static [&'static str] {
    match driver {
        DriverKind::Postgres => &["pg_restore"],
        _ => &[],
    }
}

pub fn find_program(names: &[&str]) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    names.iter().find_map(|name| {
        std::env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    })
}

fn invalid(message: &str) -> DbError {
    DbError::InvalidConfig(String::from(message))
}

fn plain_value(value: &str, what: &str) -> Result<(), DbError> {
    if value.is_empty() || value.chars().any(char::is_control) {
        return Err(DbError::InvalidConfig(format!(
            "The {what} has characters a backup tool can't take."
        )));
    }
    Ok(())
}

fn absolute(path: &Path) -> Result<&Path, DbError> {
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(invalid("Choose a full path for the backup file."))
    }
}

fn flag(name: &str, value: impl AsRef<std::ffi::OsStr>) -> OsString {
    let mut argument = OsString::from(name);
    argument.push("=");
    argument.push(value);
    argument
}

fn postgres_env(target: &ToolTarget) -> Result<Vec<(String, String)>, DbError> {
    plain_value(&target.host, "host")?;
    let mut env = vec![
        (String::from("PGHOST"), target.host.clone()),
        (String::from("PGPORT"), target.port.to_string()),
        (String::from("PGAPPNAME"), String::from("Cryo")),
        (
            String::from("PGCONNECT_TIMEOUT"),
            target.connect_timeout_secs.to_string(),
        ),
        (
            String::from("PGSSLMODE"),
            String::from(match target.ssl_mode {
                SslMode::Disable => "disable",
                SslMode::Prefer => "prefer",
                SslMode::Require => "require",
                SslMode::VerifyCa => "verify-ca",
                SslMode::VerifyFull => "verify-full",
            }),
        ),
    ];
    if target.tunneled {
        env.push((String::from("PGHOSTADDR"), String::from(LOOPBACK)));
    }
    if let Some(user) = target.user.as_deref() {
        plain_value(user, "user")?;
        env.push((String::from("PGUSER"), user.to_string()));
    }
    if let Some(database) = target.database.as_deref() {
        plain_value(database, "database")?;
        env.push((String::from("PGDATABASE"), database.to_string()));
    }
    if let Some(password) = target
        .password
        .as_deref()
        .filter(|secret| !secret.is_empty())
    {
        env.push((String::from("PGPASSWORD"), password.to_string()));
    }
    for (name, path) in [
        ("PGSSLROOTCERT", &target.ssl_ca),
        ("PGSSLCERT", &target.ssl_cert),
        ("PGSSLKEY", &target.ssl_key),
    ] {
        if let Some(path) = path {
            env.push((String::from(name), path.to_string_lossy().into_owned()));
        }
    }
    if target.ssl_mode == SslMode::VerifyFull && target.ssl_ca.is_none() {
        env.push((String::from("PGSSLROOTCERT"), String::from("system")));
    }
    Ok(env)
}

fn option_value(value: &str, what: &str) -> Result<String, DbError> {
    plain_value(value, what)?;
    Ok(format!(
        "\"{}\"",
        value.replace('\\', "\\\\").replace('"', "\\\"")
    ))
}

fn mysql_option_file(target: &ToolTarget) -> Result<String, DbError> {
    if target.tunneled && target.ssl_mode == SslMode::VerifyFull {
        return Err(invalid(
            "Backups through an SSH tunnel can't verify the server's host name. Use verify-ca for this connection, or back up without the tunnel.",
        ));
    }
    let host = if target.tunneled {
        LOOPBACK
    } else {
        target.host.as_str()
    };
    let mut file = String::from("[client]\nprotocol=tcp\n");
    file.push_str(&format!("host={}\n", option_value(host, "host")?));
    file.push_str(&format!("port={}\n", target.port));
    if let Some(user) = target.user.as_deref() {
        file.push_str(&format!("user={}\n", option_value(user, "user")?));
    }
    if let Some(password) = target
        .password
        .as_deref()
        .filter(|secret| !secret.is_empty())
    {
        file.push_str(&format!(
            "password={}\n",
            option_value(password, "password")?
        ));
    }
    let mode = match target.ssl_mode {
        SslMode::Disable => Some("DISABLED"),
        SslMode::Prefer => None,
        SslMode::Require => Some("REQUIRED"),
        SslMode::VerifyCa => Some("VERIFY_CA"),
        SslMode::VerifyFull => Some("VERIFY_IDENTITY"),
    };
    if let Some(mode) = mode {
        file.push_str(&format!("loose-ssl-mode={mode}\n"));
    }
    match target.ssl_mode {
        SslMode::Disable => file.push_str("loose-skip-ssl\n"),
        SslMode::Prefer => {}
        SslMode::Require | SslMode::VerifyCa => file.push_str("loose-ssl\n"),
        SslMode::VerifyFull => file.push_str("loose-ssl\nloose-ssl-verify-server-cert\n"),
    }
    for (name, path) in [
        ("ssl-ca", &target.ssl_ca),
        ("ssl-cert", &target.ssl_cert),
        ("ssl-key", &target.ssl_key),
    ] {
        if let Some(path) = path {
            file.push_str(&format!(
                "{name}={}\n",
                option_value(&path.to_string_lossy(), "certificate path")?
            ));
        }
    }
    Ok(file)
}

pub fn private_output(path: &Path) -> Result<(), DbError> {
    let path = absolute(path)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let file = options
        .open(path)
        .map_err(|error| DbError::InvalidConfig(format!("{}: {error}", path.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|error| DbError::InvalidConfig(format!("{}: {error}", path.display())))?;
    }
    drop(file);
    Ok(())
}

pub fn dump_command(
    target: &ToolTarget,
    program: PathBuf,
    format: DumpFormat,
    scope: DumpScope,
    output: &Path,
) -> Result<ToolSpec, DbError> {
    let output = absolute(output)?;
    match target.driver {
        DriverKind::Postgres => {
            let mut args = vec![
                OsString::from("--no-password"),
                OsString::from(match format {
                    DumpFormat::Archive => "--format=custom",
                    DumpFormat::Sql => "--format=plain",
                }),
                flag("--file", output),
            ];
            match scope {
                DumpScope::Everything => {}
                DumpScope::SchemaOnly => args.push(OsString::from("--schema-only")),
                DumpScope::DataOnly => args.push(OsString::from("--data-only")),
            }
            Ok(ToolSpec {
                program,
                args,
                env: postgres_env(target)?,
                option_file: None,
            })
        }
        DriverKind::MySql | DriverKind::MariaDb => {
            let mut args = vec![
                OsString::from("--single-transaction"),
                OsString::from("--routines"),
                OsString::from("--triggers"),
                flag("--result-file", output),
            ];
            match scope {
                DumpScope::Everything => {}
                DumpScope::SchemaOnly => args.push(OsString::from("--no-data")),
                DumpScope::DataOnly => args.push(OsString::from("--no-create-info")),
            }
            match target.database.as_deref() {
                Some(database) => {
                    plain_value(database, "database")?;
                    if database.starts_with('-') {
                        return Err(invalid(
                            "A database whose name starts with a dash can't be backed up from here.",
                        ));
                    }
                    args.push(OsString::from(database));
                }
                None => args.push(OsString::from("--all-databases")),
            }
            Ok(ToolSpec {
                program,
                args,
                env: Vec::new(),
                option_file: Some(mysql_option_file(target)?),
            })
        }
        _ => Err(invalid("This engine has no backup tool Cryo can run.")),
    }
}

pub fn restore_command(
    target: &ToolTarget,
    program: PathBuf,
    options: RestoreOptions,
    archive: &Path,
) -> Result<ToolSpec, DbError> {
    let archive = absolute(archive)?;
    if target.driver != DriverKind::Postgres {
        return Err(invalid("Restoring an archive works with PostgreSQL."));
    }
    let Some(database) = target.database.as_deref() else {
        return Err(invalid(
            "Set the database to restore into on the connection.",
        ));
    };
    plain_value(database, "database")?;
    let mut args = vec![
        OsString::from("--no-password"),
        OsString::from("--exit-on-error"),
        OsString::from("--single-transaction"),
        flag("--dbname", database),
    ];
    if options.clean {
        args.push(OsString::from("--clean"));
        args.push(OsString::from("--if-exists"));
    }
    if !options.keep_owners {
        args.push(OsString::from("--no-owner"));
        args.push(OsString::from("--no-privileges"));
    }
    args.push(archive.as_os_str().to_os_string());
    Ok(ToolSpec {
        program,
        args,
        env: postgres_env(target)?,
        option_file: None,
    })
}

struct OptionFile {
    dir: PathBuf,
    path: PathBuf,
}

impl OptionFile {
    fn create(contents: &str) -> Result<Self, DbError> {
        use std::io::Write as _;
        let failed = |error: std::io::Error| {
            DbError::Other(format!("Could not prepare the backup: {error}"))
        };
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let dir = std::env::temp_dir().join(format!("cryo-tool-{}-{unique}", std::process::id()));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt as _;
            builder.mode(0o700);
        }
        builder.create(&dir).map_err(failed)?;
        let path = dir.join("client.cnf");
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let file = Self { dir, path };
        let mut handle = options.open(&file.path).map_err(failed)?;
        handle.write_all(contents.as_bytes()).map_err(failed)?;
        Ok(file)
    }
}

impl Drop for OptionFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_dir(&self.dir);
    }
}

fn tail(bytes: &[u8]) -> String {
    let start = bytes.len().saturating_sub(STDERR_TAIL);
    String::from_utf8_lossy(&bytes[start..]).trim().to_string()
}

pub async fn run_tool(spec: ToolSpec, cancel: CancelToken) -> Result<String, DbError> {
    let option_file = spec
        .option_file
        .as_deref()
        .map(OptionFile::create)
        .transpose()?;
    let mut command = Command::new(&spec.program);
    command.env_clear();
    for name in ["PATH", "LANG", "TZ", "SYSTEMROOT", "TEMP", "TMP"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command.env("LC_MESSAGES", "C");
    if let Some(file) = option_file.as_ref() {
        command.arg(flag("--defaults-file", &file.path));
    }
    command
        .args(&spec.args)
        .envs(spec.env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let name = spec
        .program
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut child = command
        .spawn()
        .map_err(|error| DbError::Other(format!("Could not start {name}: {error}")))?;
    let mut stderr = child.stderr.take();
    let reader = async {
        let mut collected = Vec::new();
        if let Some(stderr) = stderr.as_mut() {
            let mut chunk = [0u8; 8192];
            while let Ok(read) = stderr.read(&mut chunk).await {
                if read == 0 {
                    break;
                }
                collected.extend_from_slice(&chunk[..read]);
                if collected.len() > STDERR_TAIL * 2 {
                    collected.drain(..collected.len() - STDERR_TAIL);
                }
            }
        }
        collected
    };
    let finished = async {
        let (status, output) = tokio::join!(child.wait(), reader);
        (status, output)
    };
    let outcome = tokio::select! {
        outcome = finished => Some(outcome),
        () = cancel.cancelled() => None,
    };
    drop(option_file);
    let Some((status, output)) = outcome else {
        return Err(DbError::Cancelled);
    };
    let status =
        status.map_err(|error| DbError::Other(format!("{name} did not finish: {error}")))?;
    let log = tail(&output);
    if status.success() {
        Ok(log)
    } else if log.is_empty() {
        Err(DbError::Other(format!("{name} failed ({status}).")))
    } else {
        Err(DbError::Other(log))
    }
}

pub async fn tool_version(program: PathBuf) -> Option<String> {
    let output = Command::new(&program)
        .arg("--version")
        .env("LC_MESSAGES", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(std::time::Duration::from_secs(5), output)
        .await
        .ok()?
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().next()?.trim();
    (!line.is_empty()).then(|| line.chars().take(120).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_value<'a>(spec: &'a ToolSpec, name: &str) -> Option<&'a str> {
        spec.env
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn arguments(spec: &ToolSpec) -> Vec<String> {
        spec.args
            .iter()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn postgres_dumps_keep_the_password_out_of_the_arguments() {
        let target = ToolTarget::plain(DriverKind::Postgres);
        let spec = dump_command(
            &target,
            PathBuf::from("/usr/bin/pg_dump"),
            DumpFormat::Archive,
            DumpScope::SchemaOnly,
            Path::new("/tmp/shop.dump"),
        )
        .unwrap();
        let args = arguments(&spec);
        assert_eq!(
            args,
            [
                "--no-password",
                "--format=custom",
                "--file=/tmp/shop.dump",
                "--schema-only"
            ]
        );
        assert!(args.iter().all(|argument| !argument.contains("s3cret")));
        assert_eq!(env_value(&spec, "PGPASSWORD"), Some("s3cret"));
        assert_eq!(env_value(&spec, "PGHOST"), Some("db.internal"));
        assert_eq!(env_value(&spec, "PGHOSTADDR"), None);
        assert_eq!(env_value(&spec, "PGDATABASE"), Some("shop"));
        assert!(spec.option_file.is_none());
    }

    #[test]
    fn tunnels_keep_the_real_host_for_certificate_checks() {
        let mut target = ToolTarget::plain(DriverKind::Postgres);
        target.tunneled = true;
        target.port = 40123;
        target.ssl_mode = SslMode::VerifyFull;
        let spec = dump_command(
            &target,
            PathBuf::from("pg_dump"),
            DumpFormat::Sql,
            DumpScope::Everything,
            Path::new("/tmp/a.sql"),
        )
        .unwrap();
        assert_eq!(env_value(&spec, "PGHOST"), Some("db.internal"));
        assert_eq!(env_value(&spec, "PGHOSTADDR"), Some("127.0.0.1"));
        assert_eq!(env_value(&spec, "PGPORT"), Some("40123"));
        assert_eq!(env_value(&spec, "PGSSLMODE"), Some("verify-full"));
        target.driver = DriverKind::MariaDb;
        assert!(
            dump_command(
                &target,
                PathBuf::from("mariadb-dump"),
                DumpFormat::Sql,
                DumpScope::Everything,
                Path::new("/tmp/a.sql"),
            )
            .is_err()
        );
    }

    #[test]
    fn mysql_dumps_put_credentials_in_the_option_file() {
        let mut target = ToolTarget::plain(DriverKind::MySql);
        target.password = Some(String::from("pa\"ss\\word"));
        target.port = 3306;
        let spec = dump_command(
            &target,
            PathBuf::from("mysqldump"),
            DumpFormat::Sql,
            DumpScope::DataOnly,
            Path::new("/tmp/shop.sql"),
        )
        .unwrap();
        let args = arguments(&spec);
        assert_eq!(args.last().map(String::as_str), Some("shop"));
        assert!(args.contains(&String::from("--no-create-info")));
        assert!(args.iter().all(|argument| !argument.contains("pa\"ss")));
        assert!(spec.env.is_empty());
        let file = spec.option_file.unwrap();
        assert!(file.starts_with("[client]\n"));
        assert!(file.contains("password=\"pa\\\"ss\\\\word\"\n"));
        assert!(file.contains("host=\"db.internal\"\n"));
        target.database = None;
        let all = dump_command(
            &target,
            PathBuf::from("mysqldump"),
            DumpFormat::Sql,
            DumpScope::Everything,
            Path::new("/tmp/all.sql"),
        )
        .unwrap();
        assert_eq!(
            arguments(&all).last().map(String::as_str),
            Some("--all-databases")
        );
    }

    #[test]
    fn unsafe_values_and_paths_are_refused() {
        let mut target = ToolTarget::plain(DriverKind::MySql);
        target.database = Some(String::from("--result-file=/etc/passwd"));
        let dump = |target: &ToolTarget, path: &str| {
            dump_command(
                target,
                PathBuf::from("mysqldump"),
                DumpFormat::Sql,
                DumpScope::Everything,
                Path::new(path),
            )
        };
        assert!(dump(&target, "/tmp/a.sql").is_err());
        target.database = Some(String::from("shop"));
        assert!(dump(&target, "relative.sql").is_err());
        target.password = Some(String::from("line\nbreak"));
        assert!(dump(&target, "/tmp/a.sql").is_err());
        let mut postgres = ToolTarget::plain(DriverKind::Postgres);
        postgres.host = String::from("bad\nhost");
        assert!(
            restore_command(
                &postgres,
                PathBuf::from("pg_restore"),
                RestoreOptions::default(),
                Path::new("/tmp/a.dump"),
            )
            .is_err()
        );
    }

    #[test]
    fn restores_run_in_one_transaction_and_drop_owners_by_default() {
        let target = ToolTarget::plain(DriverKind::Postgres);
        let spec = restore_command(
            &target,
            PathBuf::from("pg_restore"),
            RestoreOptions {
                clean: true,
                keep_owners: false,
            },
            Path::new("/tmp/shop.dump"),
        )
        .unwrap();
        assert_eq!(
            arguments(&spec),
            [
                "--no-password",
                "--exit-on-error",
                "--single-transaction",
                "--dbname=shop",
                "--clean",
                "--if-exists",
                "--no-owner",
                "--no-privileges",
                "/tmp/shop.dump"
            ]
        );
        assert!(
            restore_command(
                &ToolTarget::plain(DriverKind::MySql),
                PathBuf::from("mysql"),
                RestoreOptions::default(),
                Path::new("/tmp/a.sql"),
            )
            .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn backup_files_are_private_even_when_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("cryo-private-output-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shop.dump");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        private_output(&path).unwrap();
        let meta = std::fs::metadata(&path).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert_eq!(meta.len(), 0);
        assert!(private_output(Path::new("relative.dump")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn option_files_are_private_and_removed() {
        let file = OptionFile::create("[client]\n").unwrap();
        let path = file.path.clone();
        assert!(path.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        drop(file);
        assert!(!path.exists());
        assert!(!path.parent().unwrap().exists());
    }
}
