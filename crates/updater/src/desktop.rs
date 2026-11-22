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

pub fn integrate(appimage: &Path, icon: &[u8]) -> std::io::Result<bool> {
    let Some(data) = data_home() else {
        return Ok(false);
    };
    if !crate::trust::trusted(appimage) {
        return Ok(false);
    }
    integrate_into(&data, appimage, icon)
}

fn integrate_into(data: &Path, appimage: &Path, icon: &[u8]) -> std::io::Result<bool> {
    let desktop = data.join("applications").join(format!("{APP_ID}.desktop"));
    let wanted = entry(appimage);
    let current = std::fs::read_to_string(&desktop).ok();
    if current.as_deref().is_some_and(|text| !text.contains(MARKER)) {
        return Ok(false);
    }
    let icon_path = data
        .join("icons/hicolor/256x256/apps")
        .join(format!("{APP_ID}.png"));
    let mut changed = false;
    if std::fs::read(&icon_path).ok().as_deref() != Some(icon) {
        std::fs::create_dir_all(icon_path.parent().unwrap_or(data))?;
        let staged = icon_path.with_extension("png.new");
        std::fs::write(&staged, icon)?;
        std::fs::rename(&staged, &icon_path)?;
        changed = true;
    }
    if current.as_deref() == Some(wanted.as_str()) {
        return Ok(changed);
    }
    std::fs::create_dir_all(desktop.parent().unwrap_or(data))?;
    let staged = desktop.with_extension("desktop.new");
    std::fs::write(&staged, wanted)?;
    std::fs::rename(&staged, &desktop)?;
    Ok(true)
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
        assert!(integrate_into(&data, Path::new("/apps/Cryo.AppImage"), b"png").unwrap());
        assert!(!integrate_into(&data, Path::new("/apps/Cryo.AppImage"), b"png").unwrap());
        assert!(integrate_into(&data, Path::new("/other/Cryo.AppImage"), b"png").unwrap());
        let text = std::fs::read_to_string(data.join("applications/dev.cryo.Cryo.desktop")).unwrap();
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
        assert!(integrate_into(&data, Path::new("/apps/Cryo.AppImage"), b"old").unwrap());
        assert!(integrate_into(&data, Path::new("/apps/Cryo.AppImage"), b"new").unwrap());
        assert_eq!(
            std::fs::read(data.join("icons/hicolor/256x256/apps/dev.cryo.Cryo.png")).unwrap(),
            b"new"
        );
        assert!(!integrate_into(&data, Path::new("/apps/Cryo.AppImage"), b"new").unwrap());
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn an_entry_from_a_package_is_left_alone() {
        let data = scratch("package");
        let desktop = data.join("applications/dev.cryo.Cryo.desktop");
        std::fs::create_dir_all(desktop.parent().unwrap()).unwrap();
        std::fs::write(&desktop, "[Desktop Entry]\nExec=cryo\n").unwrap();
        assert!(!integrate_into(&data, Path::new("/apps/Cryo.AppImage"), b"png").unwrap());
        assert_eq!(
            std::fs::read_to_string(&desktop).unwrap(),
            "[Desktop Entry]\nExec=cryo\n"
        );
        std::fs::remove_dir_all(&data).unwrap();
    }
}
