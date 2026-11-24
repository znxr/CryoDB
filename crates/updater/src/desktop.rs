use std::path::{Path, PathBuf};

const APP_ID: &str = "dev.cryo.Cryo";
const MARKER: &str = "X-Cryo-AppImage=true";

fn data_home() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".local/share"))
        })
}

fn exec_quote(path: &Path) -> String {
    let mut out = String::from("\"");
    for ch in path.to_string_lossy().chars() {
        if matches!(ch, '"' | '`' | '$' | '\\') {
            out.push('\\');
        }
        if ch == '%' {
            out.push('%');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

fn entry(appimage: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Cryo\n\
         GenericName=Database client\n\
         Comment=Fast multi-database client with an AI assistant\n\
         TryExec={}\n\
         Exec={} %U\n\
         Icon={APP_ID}\n\
         Terminal=false\n\
         Categories=Development;Database;\n\
         Keywords=sql;database;postgres;mysql;mariadb;sqlite;client;\n\
         StartupNotify=true\n\
         StartupWMClass={APP_ID}\n\
         {MARKER}\n",
        appimage.to_string_lossy(),
        exec_quote(appimage)
    )
}

pub fn integrate(appimage: &Path, icons: &[(u32, &[u8])]) -> std::io::Result<bool> {
    let Some(data) = data_home() else {
        return Ok(false);
    };
    if !crate::trust::trusted(appimage) {
        return Ok(false);
    }
    integrate_into(&data, appimage, icons)
}

fn exec_target(text: &str) -> Option<String> {
    let value = text
        .lines()
        .find_map(|line| line.strip_prefix("Exec="))?
        .trim_start();
    if let Some(rest) = value.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = rest.chars();
        while let Some(ch) = chars.next() {
            match ch {
                '"' => return Some(out),
                '\\' => out.push(chars.next()?),
                _ => out.push(ch),
            }
        }
        None
    } else {
        value.split_whitespace().next().map(str::to_owned)
    }
}

fn owned(text: &str, appimage: &Path) -> bool {
    text.contains(MARKER)
        || (text.lines().any(|line| line == format!("Icon={APP_ID}"))
            && exec_target(text).as_deref() == Some(&*appimage.to_string_lossy()))
}

fn replace(path: &Path, bytes: &[u8]) -> std::io::Result<bool> {
    if std::fs::read(path).ok().as_deref() == Some(bytes) {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut staged = path.as_os_str().to_owned();
    staged.push(".new");
    std::fs::write(&staged, bytes)?;
    std::fs::rename(&staged, path)?;
    Ok(true)
}

fn integrate_into(data: &Path, appimage: &Path, icons: &[(u32, &[u8])]) -> std::io::Result<bool> {
    let desktop = data.join("applications").join(format!("{APP_ID}.desktop"));
    let wanted = entry(appimage);
    let current = std::fs::read_to_string(&desktop).ok();
    if current
        .as_deref()
        .is_some_and(|text| !owned(text, appimage))
    {
        return Ok(false);
    }
    let theme = data.join("icons/hicolor");
    let mut icons_changed = false;
    for (size, bytes) in icons {
        let path = theme
            .join(format!("{size}x{size}/apps"))
            .join(format!("{APP_ID}.png"));
        icons_changed |= replace(&path, bytes)?;
    }
    if icons_changed && let Ok(dir) = std::fs::File::open(&theme) {
        let _ = dir.set_modified(std::time::SystemTime::now());
    }
    let entry_changed =
        current.as_deref() != Some(wanted.as_str()) && replace(&desktop, wanted.as_bytes())?;
    Ok(icons_changed || entry_changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cryo-desktop-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn exec_paths_are_quoted_for_desktop_files() {
        assert_eq!(
            exec_quote(Path::new("/home/a b/it's $x \"q\" 100%.AppImage")),
            "\"/home/a b/it's \\$x \\\"q\\\" 100%%.AppImage\""
        );
    }

    #[test]
    fn writes_the_entry_once_and_follows_a_moved_appimage() {
        let data = scratch("moved");
        assert!(integrate_into(&data, Path::new("/apps/Cryo.AppImage"), &[(256, b"png")]).unwrap());
        assert!(
            !integrate_into(&data, Path::new("/apps/Cryo.AppImage"), &[(256, b"png")]).unwrap()
        );
        assert!(
            integrate_into(&data, Path::new("/other/Cryo.AppImage"), &[(256, b"png")]).unwrap()
        );
        let text =
            std::fs::read_to_string(data.join("applications/dev.cryo.Cryo.desktop")).unwrap();
        assert!(text.contains("Exec=\"/other/Cryo.AppImage\" %U"));
        assert_eq!(
            std::fs::read(data.join("icons/hicolor/256x256/apps/dev.cryo.Cryo.png")).unwrap(),
            b"png"
        );
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn a_new_icon_replaces_the_old_one() {
        let data = scratch("icon");
        assert!(integrate_into(&data, Path::new("/apps/Cryo.AppImage"), &[(256, b"old")]).unwrap());
        assert!(integrate_into(&data, Path::new("/apps/Cryo.AppImage"), &[(256, b"new")]).unwrap());
        assert_eq!(
            std::fs::read(data.join("icons/hicolor/256x256/apps/dev.cryo.Cryo.png")).unwrap(),
            b"new"
        );
        assert!(
            !integrate_into(&data, Path::new("/apps/Cryo.AppImage"), &[(256, b"new")]).unwrap()
        );
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn an_entry_from_a_package_is_left_alone() {
        let data = scratch("package");
        let desktop = data.join("applications/dev.cryo.Cryo.desktop");
        std::fs::create_dir_all(desktop.parent().unwrap()).unwrap();
        std::fs::write(&desktop, "[Desktop Entry]\nExec=cryo\n").unwrap();
        assert!(
            !integrate_into(&data, Path::new("/apps/Cryo.AppImage"), &[(256, b"png")]).unwrap()
        );
        assert_eq!(
            std::fs::read_to_string(&desktop).unwrap(),
            "[Desktop Entry]\nExec=cryo\n"
        );
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn every_icon_size_is_written() {
        let data = scratch("sizes");
        let icons: [(u32, &[u8]); 2] = [(16, b"small"), (256, b"big")];
        assert!(integrate_into(&data, Path::new("/apps/Cryo.AppImage"), &icons).unwrap());
        assert_eq!(
            std::fs::read(data.join("icons/hicolor/16x16/apps/dev.cryo.Cryo.png")).unwrap(),
            b"small"
        );
        assert_eq!(
            std::fs::read(data.join("icons/hicolor/256x256/apps/dev.cryo.Cryo.png")).unwrap(),
            b"big"
        );
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn an_entry_from_an_older_cryo_for_the_same_appimage_is_taken_over() {
        let data = scratch("legacy");
        let desktop = data.join("applications/dev.cryo.Cryo.desktop");
        std::fs::create_dir_all(desktop.parent().unwrap()).unwrap();
        std::fs::write(
            &desktop,
            "[Desktop Entry]\nName=Cryo\nExec=/apps/Cryo %U\nIcon=dev.cryo.Cryo\n",
        )
        .unwrap();
        assert!(!integrate_into(&data, Path::new("/elsewhere/Cryo"), &[(256, b"png")]).unwrap());
        assert!(integrate_into(&data, Path::new("/apps/Cryo"), &[(256, b"png")]).unwrap());
        assert!(std::fs::read_to_string(&desktop).unwrap().contains(MARKER));
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn exec_targets_are_read_quoted_or_bare() {
        assert_eq!(
            exec_target("Exec=\"/a b/it\\$x\" %U\n").as_deref(),
            Some("/a b/it$x")
        );
        assert_eq!(
            exec_target("Exec=/apps/Cryo %U").as_deref(),
            Some("/apps/Cryo")
        );
        assert_eq!(exec_target("Name=Cryo"), None);
    }
}
