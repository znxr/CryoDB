use std::path::{Path, PathBuf};

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum CommandState {
    Installed { path: PathBuf, on_path: bool },
    Missing,
    Taken(PathBuf),
    Unavailable(String),
}

#[cfg(windows)]
const CLI_NAME: &str = "cryo.exe";
#[cfg(not(windows))]
const CLI_NAME: &str = "cryo-cli";

pub fn cli_binary() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let exe = exe.canonicalize().unwrap_or(exe);
    let dir = exe.parent()?;
    [dir.join("bin").join(CLI_NAME), dir.join(CLI_NAME)]
        .into_iter()
        .find(|path| path.is_file() && *path != exe)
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

fn on_path(dir: &Path) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|value| std::env::split_paths(&value).any(|entry| entry == dir))
}

fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

#[cfg(not(windows))]
fn launcher() -> Option<String> {
    let appimage = appimage()?;
    Some(format!(
        "#!/bin/sh\nexec {} --cli \"$@\"\n",
        shell_quote(&appimage.to_string_lossy())
    ))
}

#[cfg(not(windows))]
fn ours(link: &Path) -> bool {
    if let Ok(points) = std::fs::read_link(link) {
        return points.file_name().is_some_and(|name| name == CLI_NAME);
    }
    std::fs::read_to_string(link)
        .is_ok_and(|text| text.starts_with("#!/bin/sh\nexec ") && text.contains(" --cli \"$@\""))
}

#[cfg(target_os = "macos")]
fn command_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from("/usr/local/bin")];
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/bin"));
    }
    dirs
}

#[cfg(all(unix, not(target_os = "macos")))]
fn command_dirs() -> Vec<PathBuf> {
    std::env::var_os("HOME")
        .map(|home| vec![PathBuf::from(home).join(".local/bin")])
        .unwrap_or_default()
}

#[cfg(not(windows))]
pub fn state() -> CommandState {
    if cli_binary().is_none() && appimage().is_none() {
        return CommandState::Unavailable(String::from(
            "This copy of Cryo has no command-line tool next to it.",
        ));
    }
    let mut taken = None;
    for dir in command_dirs() {
        let path = dir.join("cryo");
        if path.symlink_metadata().is_err() {
            continue;
        }
        if ours(&path) {
            return CommandState::Installed {
                on_path: on_path(&dir),
                path,
            };
        }
        taken.get_or_insert(path);
    }
    match taken {
        Some(path) => CommandState::Taken(path),
        None => CommandState::Missing,
    }
}

#[cfg(not(windows))]
fn write_command(path: &Path) -> Result<(), String> {
    let dir = path.parent().ok_or("No folder for the command.")?;
    std::fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    if path.symlink_metadata().is_ok() {
        if !ours(path) {
            return Err(format!(
                "{} already exists and is not Cryo's.",
                path.display()
            ));
        }
        std::fs::remove_file(path).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    match launcher() {
        Some(script) => {
            use std::os::unix::fs::PermissionsExt;
            let staged = path.with_extension("cryo-new");
            std::fs::write(&staged, script)
                .and_then(|()| {
                    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))
                })
                .and_then(|()| std::fs::rename(&staged, path))
                .map_err(|error| format!("{}: {error}", path.display()))
        }
        None => {
            let binary = cli_binary().ok_or("The command-line tool is missing.")?;
            std::os::unix::fs::symlink(&binary, path)
                .map_err(|error| format!("{}: {error}", path.display()))
        }
    }
}

#[cfg(target_os = "macos")]
fn install_with_admin(binary: &Path) -> Result<PathBuf, String> {
    let installed = ["/Applications/", "/System/Applications/"]
        .iter()
        .any(|prefix| binary.starts_with(prefix))
        || std::env::var_os("HOME")
            .is_some_and(|home| binary.starts_with(PathBuf::from(home).join("Applications")));
    if !installed || binary.to_string_lossy().contains("AppTranslocation") {
        return Err(String::from(
            "Move Cryo to the Applications folder first, then install the command.",
        ));
    }
    let status = std::process::Command::new("/usr/bin/osascript")
        .args([
            "-e",
            "on run argv",
            "-e",
            "do shell script \"mkdir -p /usr/local/bin && ln -sfn \" & quoted form of (item 1 of argv) & \" /usr/local/bin/cryo\" with administrator privileges",
            "-e",
            "end run",
        ])
        .arg(binary)
        .status()
        .map_err(|error| error.to_string())?;
    if status.success() {
        Ok(PathBuf::from("/usr/local/bin/cryo"))
    } else {
        Err(String::from("The command was not installed."))
    }
}

#[cfg(not(windows))]
pub fn install() -> Result<PathBuf, String> {
    let dirs = command_dirs();
    let first = dirs
        .first()
        .ok_or("No home folder to install into.")?
        .join("cryo");
    match write_command(&first) {
        Ok(()) => Ok(first),
        #[cfg(target_os = "macos")]
        Err(_) if first.symlink_metadata().is_err() || ours(&first) => {
            let binary = cli_binary().ok_or("The command-line tool is missing.")?;
            install_with_admin(&binary)
        }
        Err(error) => Err(error),
    }
}

#[cfg(not(windows))]
pub fn uninstall() -> Result<(), String> {
    for dir in command_dirs() {
        let path = dir.join("cryo");
        if path.symlink_metadata().is_ok() && ours(&path) {
            std::fs::remove_file(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        }
    }
    Ok(())
}

#[cfg(windows)]
fn user_path() -> Option<String> {
    let output = std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "[Environment]::GetEnvironmentVariable('Path','User')",
        ])
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[cfg(windows)]
fn listed(path_value: &str, dir: &Path) -> bool {
    let wanted = dir.to_string_lossy().trim_end_matches('\\').to_lowercase();
    path_value
        .split(';')
        .any(|entry| entry.trim().trim_end_matches('\\').to_lowercase() == wanted)
}

#[cfg(windows)]
pub fn state() -> CommandState {
    let Some(binary) = cli_binary() else {
        return CommandState::Unavailable(String::from(
            "This copy of Cryo has no command-line tool next to it.",
        ));
    };
    let Some(dir) = binary.parent().map(Path::to_path_buf) else {
        return CommandState::Missing;
    };
    match user_path() {
        Some(value) if listed(&value, &dir) => CommandState::Installed {
            on_path: on_path(&dir),
            path: binary,
        },
        _ => CommandState::Missing,
    }
}

#[cfg(windows)]
fn set_user_path(script: &str, dir: &Path) -> Result<(), String> {
    let status = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("CRYO_BIN_DIR", dir)
        .status()
        .map_err(|error| error.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(String::from("Windows did not accept the change to PATH."))
    }
}

#[cfg(windows)]
pub fn install() -> Result<PathBuf, String> {
    let binary = cli_binary().ok_or("The command-line tool is missing.")?;
    let dir = binary.parent().ok_or("No folder for the command.")?;
    set_user_path(
        "$d=$env:CRYO_BIN_DIR; $p=[Environment]::GetEnvironmentVariable('Path','User'); \
         if ($null -eq $p) { $p = '' }; \
         $parts = $p -split ';' | Where-Object { $_ -ne '' }; \
         if (-not ($parts | Where-Object { $_.TrimEnd('\\') -ieq $d.TrimEnd('\\') })) { \
         [Environment]::SetEnvironmentVariable('Path', (($parts + $d) -join ';'), 'User') }",
        dir,
    )?;
    Ok(binary)
}

#[cfg(windows)]
pub fn uninstall() -> Result<(), String> {
    let binary = cli_binary().ok_or("The command-line tool is missing.")?;
    let dir = binary.parent().ok_or("No folder for the command.")?;
    set_user_path(
        "$d=$env:CRYO_BIN_DIR; $p=[Environment]::GetEnvironmentVariable('Path','User'); \
         if ($null -ne $p) { $parts = $p -split ';' | Where-Object { $_ -ne '' -and $_.TrimEnd('\\') -ine $d.TrimEnd('\\') }; \
         [Environment]::SetEnvironmentVariable('Path', ($parts -join ';'), 'User') }",
        dir,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_quotes_survive_the_launcher() {
        assert_eq!(
            shell_quote("/a b/it's.AppImage"),
            "'/a b/it'\\''s.AppImage'"
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn foreign_commands_are_left_alone() {
        let dir = std::env::temp_dir().join(format!("cryo-command-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cryo");
        std::fs::write(&path, "#!/bin/sh\necho someone else\n").unwrap();
        assert!(!ours(&path));
        assert!(write_command(&path).is_err());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "#!/bin/sh\necho someone else\n"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
