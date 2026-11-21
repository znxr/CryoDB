use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use crate::error::CliError;

pub const CONNECTION_FLAG: &str = "--connection";

#[cfg(target_os = "macos")]
const APP_NAMES: &[&str] = &["cryo", "Cryo", "cryo-app"];
#[cfg(target_os = "windows")]
const APP_NAMES: &[&str] = &["..\\Cryo.exe", "Cryo.exe", "cryo-app.exe"];
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const APP_NAMES: &[&str] = &["cryo", "cryo-app"];

pub fn app_binary() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let exe = exe.canonicalize().unwrap_or(exe);
    let dir = exe.parent()?;
    APP_NAMES
        .iter()
        .map(|name| dir.join(name))
        .filter_map(|path| path.canonicalize().ok())
        .find(|path| path.is_file() && !same(path, &exe))
}

fn same(a: &Path, b: &Path) -> bool {
    if cfg!(target_os = "windows") || cfg!(target_os = "macos") {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

fn appimage() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("APPIMAGE")?);
    let mount = PathBuf::from(std::env::var_os("APPDIR")?);
    let exe = std::env::current_exe().ok()?;
    let inside = exe
        .canonicalize()
        .unwrap_or(exe)
        .starts_with(mount.canonicalize().unwrap_or(mount));
    (inside && path.is_file()).then_some(path)
}

pub fn open(connection: Option<u32>) -> Result<(), CliError> {
    let app = appimage().or_else(app_binary).ok_or_else(|| {
        CliError::not_found("Could not find the Cryo app next to this command.")
            .with_hint("Open Cryo from your applications menu.")
    })?;
    let mut command = Command::new(&app);
    if let Some(id) = connection {
        command.arg(CONNECTION_FLAG).arg(id.to_string());
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    detach(&mut command);
    command
        .spawn()
        .map(drop)
        .map_err(|error| CliError::general(format!("Could not start Cryo: {error}")))
}

#[cfg(unix)]
fn detach(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
}

#[cfg(windows)]
fn detach(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
}

#[cfg(not(any(unix, windows)))]
fn detach(_: &mut Command) {}
