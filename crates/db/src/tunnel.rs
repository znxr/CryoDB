use std::{
    fmt,
    io::Write,
    net::{Ipv4Addr, SocketAddr, TcpListener as StdListener},
    path::{Path, PathBuf},
    process::Stdio,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

use tokio::{
    io::AsyncReadExt,
    net::TcpStream,
    process::{Child, Command},
};

use crate::error::DbError;

pub const ASKPASS_ENV: &str = "CRYO_SSH_ASKPASS_FILE";
const PROBE_INTERVAL: Duration = Duration::from_millis(150);
const STDERR_LIMIT: usize = 16 * 1024;
const SAFE_OPENSSH: (u32, u32) = (9, 9);

static NEXT_SECRET: AtomicU64 = AtomicU64::new(1);
static ASKPASS_PROGRAM: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub fn set_askpass_program(path: PathBuf) {
    let _ = ASKPASS_PROGRAM.set(path);
}

fn askpass_program() -> Result<PathBuf, DbError> {
    match ASKPASS_PROGRAM.get() {
        Some(path) => Ok(path.clone()),
        None => std::env::current_exe()
            .map_err(|error| tunnel_error(format!("cannot locate Cryo ({error})."))),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SshAuth {
    Password,
    #[default]
    Key,
    Agent,
}

#[derive(Clone, PartialEq, Eq, Default)]
pub struct SshParams {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: SshAuth,
    pub key_path: Option<PathBuf>,
    pub jump_host: Option<String>,
    pub secret: Option<String>,
    pub use_agent: bool,
    pub known_hosts_file: Option<PathBuf>,
}

impl fmt::Debug for SshParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SshParams")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("user", &self.user)
            .field("auth", &self.auth)
            .field("key_path", &self.key_path)
            .field("jump_host", &self.jump_host)
            .field("secret", &self.secret.as_ref().map(|_| "<redacted>"))
            .field("use_agent", &self.use_agent)
            .field("known_hosts_file", &self.known_hosts_file)
            .finish()
    }
}

pub enum Listen<'a> {
    Port(u16),
    Socket(&'a Path),
}

pub struct Tunnel {
    child: Child,
    secret_file: Option<PathBuf>,
    socket_dir: Option<PathBuf>,
    pub local_port: u16,
    pub socket: Option<PathBuf>,
    pub warning: Option<String>,
}

impl fmt::Debug for Tunnel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tunnel")
            .field("local_port", &self.local_port)
            .field("socket", &self.socket)
            .finish()
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        if let Some(path) = self.secret_file.take() {
            let _ = std::fs::remove_file(path);
        }
        if let Some(dir) = self.socket_dir.take() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

fn tunnel_error(message: impl Into<String>) -> DbError {
    DbError::Other(i18n::tf("SSH tunnel: {}", &[&message.into()]))
}

fn safe_token(value: &str, what: &str, extra: &[char]) -> Result<(), DbError> {
    if value.is_empty() {
        return Err(tunnel_error(format!("the {what} is empty.")));
    }
    if value.starts_with('-') {
        return Err(tunnel_error(format!("the {what} cannot start with '-'.")));
    }
    let allowed =
        |ch: char| ch.is_ascii_alphanumeric() || "._-".contains(ch) || extra.contains(&ch);
    if !value.chars().all(allowed) {
        return Err(tunnel_error(format!(
            "the {what} contains characters that are not allowed."
        )));
    }
    Ok(())
}

pub fn validate(params: &SshParams, target_host: &str) -> Result<(), DbError> {
    safe_token(params.host.trim(), "SSH host", &[':', '[', ']', '%'])?;
    if !params.user.trim().is_empty() {
        safe_token(params.user.trim(), "SSH user", &['@', '\\'])?;
    }
    if let Some(jump) = params
        .jump_host
        .as_deref()
        .map(str::trim)
        .filter(|jump| !jump.is_empty())
    {
        for hop in jump.split(',') {
            safe_token(hop.trim(), "jump host", &[':', '[', ']', '%', '@'])?;
        }
    }
    safe_token(target_host.trim(), "database host", &[':', '[', ']', '%'])?;
    if params.port == 0 {
        return Err(tunnel_error(i18n::t(
            "the SSH port must be between 1 and 65535.",
        )));
    }
    if cfg!(not(unix))
        && params.auth != SshAuth::Agent
        && params
            .jump_host
            .as_deref()
            .is_some_and(|jump| !jump.trim().is_empty())
        && params
            .secret
            .as_deref()
            .is_some_and(|secret| !secret.is_empty())
    {
        return Err(tunnel_error(i18n::t(
            "jump hosts with an SSH password or passphrase are not supported on this system yet. Use ssh-agent instead.",
        )));
    }
    match params.auth {
        SshAuth::Key => {
            let Some(path) = params.key_path.as_deref() else {
                return Err(tunnel_error(i18n::t("choose a private key file.")));
            };
            if !path.is_file() {
                return Err(tunnel_error(format!(
                    "the private key {} does not exist.",
                    path.display()
                )));
            }
        }
        SshAuth::Password if params.secret.as_deref().is_none_or(str::is_empty) => {
            return Err(tunnel_error(i18n::t("enter the SSH password.")));
        }
        _ => {}
    }
    Ok(())
}

fn forward_host(host: &str) -> String {
    let host = host.trim().trim_start_matches('[').trim_end_matches(']');
    if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_string()
    }
}

pub fn ssh_arguments(
    params: &SshParams,
    listen: Listen,
    target_host: &str,
    target_port: u16,
    connect_timeout: Duration,
) -> Vec<String> {
    let mut args: Vec<String> = vec!["-N".into(), "-T".into()];
    let mut option = |key: &str, value: &str| {
        args.push("-o".into());
        args.push(format!("{key}={value}"));
    };
    option("ExitOnForwardFailure", "yes");
    if matches!(listen, Listen::Socket(_)) {
        option("StreamLocalBindMask", "0177");
        option("StreamLocalBindUnlink", "yes");
    }
    option("StrictHostKeyChecking", "accept-new");
    option("VerifyHostKeyDNS", "no");
    if let Some(path) = params.known_hosts_file.as_deref() {
        option("UserKnownHostsFile", &format!("\"{}\"", path.display()));
    }
    option("ControlMaster", "no");
    option("ControlPath", "none");
    option("ForwardAgent", "no");
    option("ForwardX11", "no");
    option("PermitLocalCommand", "no");
    option("RequestTTY", "no");
    option("ServerAliveInterval", "15");
    option("ServerAliveCountMax", "3");
    option("NumberOfPasswordPrompts", "1");
    option(
        "ConnectTimeout",
        &connect_timeout.as_secs().clamp(1, 120).to_string(),
    );
    match params.auth {
        SshAuth::Password => {
            option("BatchMode", "no");
            option("PreferredAuthentications", "password,keyboard-interactive");
            option("PubkeyAuthentication", "no");
            option("IdentityAgent", "none");
        }
        SshAuth::Key => {
            let prompts = params
                .secret
                .as_deref()
                .is_some_and(|secret| !secret.is_empty());
            option("BatchMode", if prompts { "no" } else { "yes" });
            option("PreferredAuthentications", "publickey");
            option("IdentitiesOnly", "yes");
            if !params.use_agent {
                option("IdentityAgent", "none");
            }
        }
        SshAuth::Agent => {
            option("BatchMode", "yes");
            option("PreferredAuthentications", "publickey");
        }
    }
    if let (SshAuth::Key, Some(path)) = (params.auth, params.key_path.as_deref()) {
        args.push("-i".into());
        args.push(path.display().to_string());
    }
    if let Some(jump) = params
        .jump_host
        .as_deref()
        .map(str::trim)
        .filter(|jump| !jump.is_empty())
    {
        args.push("-J".into());
        args.push(jump.to_string());
    }
    args.push("-p".into());
    args.push(params.port.to_string());
    if !params.user.trim().is_empty() {
        args.push("-l".into());
        args.push(params.user.trim().to_string());
    }
    args.push("-L".into());
    let local = match listen {
        Listen::Port(port) => format!("127.0.0.1:{port}"),
        Listen::Socket(path) => path.display().to_string(),
    };
    args.push(format!(
        "{local}:{}:{target_port}",
        forward_host(target_host)
    ));
    args.push("--".into());
    args.push(params.host.trim().to_string());
    args
}

fn ssh_program() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from("ssh.exe")
    } else {
        PathBuf::from("ssh")
    }
}

fn free_port() -> Result<u16, DbError> {
    let listener = StdListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .map_err(|error| tunnel_error(format!("no free local port ({error}).")))?;
    listener
        .local_addr()
        .map(|address| address.port())
        .map_err(|error| tunnel_error(error.to_string()))
}

fn secret_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_dir())
        .unwrap_or_else(std::env::temp_dir)
        .join("cryo-ssh")
}

fn private_dir(dir: &Path, recursive: bool) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(recursive);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

const SOCKET_PATH_LIMIT: usize = 100;

fn create_socket(name: &str) -> Option<(PathBuf, PathBuf)> {
    let base = secret_dir();
    private_dir(&base, true).ok()?;
    let dir = base.join(format!(
        "s{:x}{:x}",
        std::process::id(),
        NEXT_SECRET.fetch_add(1, Ordering::Relaxed)
    ));
    let path = dir.join(name);
    let text = path.to_str()?;
    if text.len() >= SOCKET_PATH_LIMIT || text.contains(':') || text.contains(char::is_whitespace) {
        return None;
    }
    private_dir(&dir, false).ok()?;
    Some((dir, path))
}

fn create_secret_file() -> Result<PathBuf, DbError> {
    let dir = secret_dir();
    private_dir(&dir, true)
        .map_err(|error| tunnel_error(format!("cannot prepare the password file ({error}).")))?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let name = format!(
        "{}-{nanos:x}-{}",
        std::process::id(),
        NEXT_SECRET.fetch_add(1, Ordering::Relaxed)
    );
    let path = dir.join(name);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(&path)
        .map_err(|error| tunnel_error(format!("cannot write the password file ({error}).")))?;
    Ok(path)
}

fn bind_secret(path: &Path, pid: u32, secret: &str) -> Result<(), DbError> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(path)
        .map_err(|error| tunnel_error(format!("cannot write the password file ({error}).")))?;
    file.write_all(format!("{pid}\n{secret}").as_bytes())
        .map_err(|error| tunnel_error(error.to_string()))
}

const BIND_WAIT: Duration = Duration::from_secs(5);

fn read_bound_secret(path: &Path) -> Option<(u32, String)> {
    let started = Instant::now();
    loop {
        let contents = std::fs::read_to_string(path).ok()?;
        if let Some((pid, secret)) = contents.split_once('\n') {
            return Some((pid.trim().parse().ok()?, secret.to_string()));
        }
        if started.elapsed() > BIND_WAIT {
            return None;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(unix)]
fn asked_by(pid: u32) -> bool {
    u32::try_from(unsafe { libc::getppid() }).is_ok_and(|parent| parent == pid)
}

#[cfg(not(unix))]
fn asked_by(_pid: u32) -> bool {
    true
}

pub fn parse_openssh_version(text: &str) -> Option<(u32, u32)> {
    let rest = text.trim().strip_prefix("OpenSSH_")?;
    let rest = rest
        .split(|ch: char| ch == ',' || ch.is_whitespace())
        .next()?;
    let (major, minor) = rest.split_once('.')?;
    let minor: String = minor.chars().take_while(char::is_ascii_digit).collect();
    Some((major.parse().ok()?, minor.parse().ok()?))
}

async fn version_warning() -> Option<String> {
    let output = Command::new(ssh_program()).arg("-V").output().await.ok()?;
    let text = String::from_utf8_lossy(&output.stderr).to_string();
    match parse_openssh_version(&text) {
        Some(version) if version < SAFE_OPENSSH => Some(format!(
            "{} is older than OpenSSH 9.9p2, which fixed known client vulnerabilities (CVE-2025-26465, CVE-2025-26466). Update OpenSSH.",
            text.trim()
        )),
        _ => None,
    }
}

pub fn explain_failure(stderr: &str) -> String {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("remote host identification has changed")
        || lower.contains("host key for") && lower.contains("has changed")
    {
        return String::from(i18n::t(
            "the server's host key changed since the last connection. This can mean someone is intercepting the connection. If the server was really reinstalled, remove its old entry from ~/.ssh/known_hosts and try again.",
        ));
    }
    if lower.contains("host key verification failed") {
        return String::from(i18n::t(
            "the server's host key could not be verified against ~/.ssh/known_hosts.",
        ));
    }
    if lower.contains("permission denied") {
        return String::from(i18n::t(
            "authentication failed. Check the SSH user, password or key.",
        ));
    }
    if lower.contains("could not resolve hostname") {
        return String::from(i18n::t("could not resolve the SSH host."));
    }
    if lower.contains("connection refused") {
        return String::from(i18n::t(
            "the SSH server refused the connection. Check the host and port.",
        ));
    }
    if lower.contains("connection timed out") || lower.contains("operation timed out") {
        return String::from(i18n::t("the SSH server did not answer in time."));
    }
    if lower.contains("bad permissions") || lower.contains("unprotected private key") {
        return String::from(i18n::t(
            "the private key file is readable by other users. Restrict it with chmod 600.",
        ));
    }
    if lower.contains("address already in use") {
        return String::from(i18n::t("the local port is busy."));
    }
    let line = stderr
        .lines()
        .map(str::trim)
        .rev()
        .find(|line| !line.is_empty() && !line.starts_with("Warning: Permanently added"))
        .unwrap_or("ssh exited without an error message.");
    line.to_string()
}

pub(crate) fn listeners(table: &str, port: u16) -> Vec<(bool, u32)> {
    let suffix = format!(":{port:04X}");
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let local = fields.get(1)?;
            if !local.ends_with(&suffix) || fields.get(3) != Some(&"0A") {
                return None;
            }
            let loopback = local.starts_with("0100007F:");
            Some((loopback, fields.get(7)?.parse().ok()?))
        })
        .collect()
}

pub(crate) fn tunnel_port_is_ours(tables: &[String], port: u16, ours: u32) -> bool {
    let found: Vec<(bool, u32)> = tables
        .iter()
        .flat_map(|table| listeners(table, port))
        .collect();
    found.iter().all(|(_, owner)| *owner == ours) && found.iter().any(|(loopback, _)| *loopback)
}

fn listener_is_foreign(port: u16) -> bool {
    #[cfg(target_os = "linux")]
    {
        let Ok(tcp) = std::fs::read_to_string("/proc/net/tcp") else {
            return false;
        };
        let tcp6 = std::fs::read_to_string("/proc/net/tcp6").unwrap_or_default();
        let ours = unsafe { libc::geteuid() };
        !tunnel_port_is_ours(&[tcp, tcp6], port, ours)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = port;
        false
    }
}

async fn listening(local_port: u16, socket: Option<&Path>) -> bool {
    match socket {
        #[cfg(unix)]
        Some(path) => tokio::net::UnixStream::connect(path).await.is_ok(),
        #[cfg(not(unix))]
        Some(_) => false,
        None => TcpStream::connect((Ipv4Addr::LOCALHOST, local_port))
            .await
            .is_ok(),
    }
}

pub async fn open(
    params: &SshParams,
    target_host: &str,
    target_port: u16,
    connect_timeout: Duration,
    socket_name: Option<&str>,
) -> Result<Tunnel, DbError> {
    validate(params, target_host)?;
    let warning = version_warning().await;
    let socket = if cfg!(unix) {
        socket_name.and_then(create_socket)
    } else {
        None
    };
    let local_port = match socket {
        Some(_) => 0,
        None => free_port()?,
    };
    let listen = match socket.as_ref() {
        Some((_, path)) => Listen::Socket(path),
        None => Listen::Port(local_port),
    };
    let args = ssh_arguments(params, listen, target_host, target_port, connect_timeout);
    let (socket_dir, socket) = socket.unzip();
    let secret_file = match params.secret.as_deref().filter(|secret| !secret.is_empty()) {
        Some(_) if params.auth != SshAuth::Agent => Some(create_secret_file()?),
        _ => None,
    };
    let mut command = Command::new(ssh_program());
    command
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env("LC_ALL", "C");
    if let Some(path) = secret_file.as_ref() {
        let exe = askpass_program()?;
        command
            .env("SSH_ASKPASS", exe)
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env(ASKPASS_ENV, path);
    } else {
        command
            .env_remove("SSH_ASKPASS")
            .env("SSH_ASKPASS_REQUIRE", "never");
    }
    #[cfg(target_os = "linux")]
    unsafe {
        command.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    let child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            if let Some(path) = secret_file.as_ref() {
                let _ = std::fs::remove_file(path);
            }
            if let Some(dir) = socket_dir.as_ref() {
                let _ = std::fs::remove_dir_all(dir);
            }
            return Err(tunnel_error(format!(
                "could not start ssh ({error}). Install the OpenSSH client."
            )));
        }
    };
    if let (Some(path), Some(secret)) = (secret_file.as_ref(), params.secret.as_deref()) {
        let bound = child
            .id()
            .ok_or_else(|| tunnel_error(i18n::t("ssh exited before it could be authenticated.")))
            .and_then(|pid| bind_secret(path, pid, secret));
        if let Err(error) = bound {
            let _ = std::fs::remove_file(path);
            return Err(error);
        }
    }
    let mut tunnel = Tunnel {
        child,
        secret_file,
        socket_dir,
        local_port,
        socket,
        warning,
    };
    let deadline =
        Instant::now() + connect_timeout.max(Duration::from_secs(5)) + Duration::from_secs(5);
    loop {
        if let Some(status) = tunnel
            .child
            .try_wait()
            .map_err(|error| tunnel_error(error.to_string()))?
        {
            let mut stderr = String::new();
            if let Some(mut pipe) = tunnel.child.stderr.take() {
                let mut buffer = vec![0u8; STDERR_LIMIT];
                let read = pipe.read(&mut buffer).await.unwrap_or(0);
                stderr = String::from_utf8_lossy(&buffer[..read]).to_string();
            }
            if stderr.trim().is_empty() {
                stderr = format!("ssh exited with {status}.");
            }
            return Err(tunnel_error(explain_failure(&stderr)));
        }
        if listening(tunnel.local_port, tunnel.socket.as_deref()).await {
            if tunnel.socket.is_none() && listener_is_foreign(tunnel.local_port) {
                return Err(tunnel_error(i18n::t(
                    "another user's program took the tunnel's local port. Nothing was sent to it; try again.",
                )));
            }
            if let Some(path) = tunnel.secret_file.take() {
                let _ = std::fs::remove_file(path);
            }
            return Ok(tunnel);
        }
        if Instant::now() >= deadline {
            return Err(tunnel_error(i18n::t("timed out while opening the tunnel.")));
        }
        tokio::time::sleep(PROBE_INTERVAL).await;
    }
}

fn prompt_wants_secret(prompt: &str) -> bool {
    let lower = prompt.to_ascii_lowercase();
    if lower.contains("yes/no")
        || lower.contains("fingerprint")
        || lower.contains("continue connecting")
        || lower.contains("host key")
        || lower.contains("authenticity")
    {
        return false;
    }
    lower.contains("password") || lower.contains("passphrase")
}

fn secret_file_is_private(path: &Path) -> bool {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.uid() != unsafe { libc::getuid() } || metadata.mode() & 0o077 != 0 {
            return false;
        }
    }
    path.parent() == Some(secret_dir().as_path())
}

pub fn askpass_main() -> Option<i32> {
    let path = std::env::var_os(ASKPASS_ENV)?;
    let path = PathBuf::from(path);
    let prompt = std::env::args().nth(1).unwrap_or_default();
    if !prompt_wants_secret(&prompt) || !secret_file_is_private(&path) {
        return Some(1);
    }
    let Some((pid, secret)) = read_bound_secret(&path) else {
        return Some(1);
    };
    if !asked_by(pid) {
        return Some(1);
    }
    let mut stdout = std::io::stdout();
    if stdout.write_all(secret.as_bytes()).is_err() || stdout.write_all(b"\n").is_err() {
        return Some(1);
    }
    Some(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> SshParams {
        SshParams {
            host: String::from("bastion.example.com"),
            port: 22,
            user: String::from("deploy"),
            auth: SshAuth::Agent,
            ..SshParams::default()
        }
    }

    #[test]
    fn rejects_option_injection() {
        let mut bad = params();
        bad.host = String::from("-oProxyCommand=touch /tmp/pwned");
        assert!(validate(&bad, "db").is_err());
        let mut bad = params();
        bad.user = String::from("-oProxyCommand=x");
        assert!(validate(&bad, "db").is_err());
        let mut bad = params();
        bad.jump_host = Some(String::from("ok.example.com,-oProxyCommand=x"));
        assert!(validate(&bad, "db").is_err());
        assert!(validate(&params(), "-oFoo=bar").is_err());
        assert!(validate(&params(), "db host").is_err());
        assert!(validate(&params(), "db.internal").is_ok());
    }

    #[test]
    fn builds_hardened_arguments() {
        let args = ssh_arguments(
            &params(),
            Listen::Port(40000),
            "10.0.0.5",
            5432,
            Duration::from_secs(10),
        );
        let joined = args.join(" ");
        assert!(joined.contains("StrictHostKeyChecking=accept-new"));
        assert!(joined.contains("VerifyHostKeyDNS=no"));
        assert!(joined.contains("ForwardAgent=no"));
        assert!(joined.contains("ControlPath=none"));
        assert!(joined.contains("BatchMode=yes"));
        assert!(joined.contains("-L 127.0.0.1:40000:10.0.0.5:5432"));
        assert_eq!(args[args.len() - 2], "--");
        assert_eq!(args.last().map(String::as_str), Some("bastion.example.com"));
        let ipv6 = ssh_arguments(
            &params(),
            Listen::Port(1),
            "::1",
            5432,
            Duration::from_secs(10),
        );
        let socket = Path::new("/run/user/1000/cryo-ssh/s1/.s.PGSQL.5432");
        let local = ssh_arguments(
            &params(),
            Listen::Socket(socket),
            "db.internal",
            5432,
            Duration::from_secs(10),
        );
        let joined_local = local.join(" ");
        assert!(
            joined_local.contains("-L /run/user/1000/cryo-ssh/s1/.s.PGSQL.5432:db.internal:5432")
        );
        assert!(joined_local.contains("StreamLocalBindMask=0177"));
        assert!(!joined.contains("StreamLocalBindMask"));
        assert!(ipv6.iter().any(|arg| arg == "127.0.0.1:1:[::1]:5432"));
    }

    #[test]
    fn secrets_are_bound_to_the_outer_ssh_process() {
        let dir = std::env::temp_dir().join(format!("cryo-askpass-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("secret");
        std::fs::write(&path, "").unwrap();
        bind_secret(&path, 4242, "pa\nss").unwrap();
        assert_eq!(
            read_bound_secret(&path),
            Some((4242, String::from("pa\nss")))
        );
        assert!(!asked_by(4242) || cfg!(not(unix)));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn askpass_never_answers_host_key_questions() {
        assert!(!prompt_wants_secret(
            "Are you sure you want to continue connecting (yes/no/[fingerprint])?"
        ));
        assert!(!prompt_wants_secret(
            "Host key fingerprint is SHA256:abc. Password?"
        ));
        assert!(prompt_wants_secret("deploy@bastion's password: "));
        assert!(prompt_wants_secret(
            "Enter passphrase for key '/home/u/.ssh/id_ed25519': "
        ));
    }

    #[test]
    fn reads_openssh_versions() {
        assert_eq!(
            parse_openssh_version("OpenSSH_10.6p1, OpenSSL 3.6.5"),
            Some((10, 6))
        );
        assert_eq!(parse_openssh_version("OpenSSH_9.9p2 Debian"), Some((9, 9)));
        assert_eq!(parse_openssh_version("OpenSSH_8.4p1"), Some((8, 4)));
        assert!(parse_openssh_version("PuTTY").is_none());
    }

    #[test]
    fn explains_changed_host_keys() {
        let message = explain_failure(
            "@@@@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @@@@\nHost key verification failed.",
        );
        assert!(message.contains("intercepting"));
    }

    #[test]
    fn the_tunnel_port_must_belong_to_us_on_loopback_only() {
        let head = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n";
        let row = |address: &str, state: &str, uid: u32| {
            format!(
                "   0: {address} 00000000:0000 {state} 00000000:00000000 00:00000000 00000000  {uid}        0 5 1 0 100 0 0 10 0\n"
            )
        };
        let table = |rows: &[String]| format!("{head}{}", rows.concat());
        let ours = table(&[row("0100007F:9C41", "0A", 1000)]);
        assert!(tunnel_port_is_ours(
            std::slice::from_ref(&ours),
            40001,
            1000
        ));
        assert!(!tunnel_port_is_ours(
            std::slice::from_ref(&ours),
            40001,
            1001
        ));
        assert!(!tunnel_port_is_ours(
            std::slice::from_ref(&ours),
            40002,
            1000
        ));
        let wildcard = table(&[row("00000000:9C41", "0A", 1001)]);
        assert!(!tunnel_port_is_ours(
            std::slice::from_ref(&wildcard),
            40001,
            1000
        ));
        assert!(!tunnel_port_is_ours(&[ours.clone(), wildcard], 40001, 1000));
        let v6 = table(&[row("00000000000000000000000000000000:9C41", "0A", 1001)]);
        assert!(!tunnel_port_is_ours(&[ours.clone(), v6], 40001, 1000));
        let connected = table(&[row("0100007F:9C41", "01", 1001)]);
        assert!(tunnel_port_is_ours(&[ours, connected], 40001, 1000));
    }
}
