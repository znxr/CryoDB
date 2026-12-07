use std::io::Read;
use std::path::{Path, PathBuf};

pub const BRIDGE_FILE: &str = "bridge.json";
const BRIDGE_LIMIT: u64 = 64 * 1024;
const PLIST_LIMIT: u64 = 256 * 1024;
const BUNDLE_ID: &str = "dev.znxr.cryodb";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrashError {
    Gone,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegacyApp {
    path: PathBuf,
}

impl LegacyApp {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn move_to_trash(&self) -> Result<(), TrashError> {
        if !is_cryodb(&self.path) {
            return Err(TrashError::Gone);
        }
        trash::delete(&self.path).map_err(|error| TrashError::Failed(error.to_string()))
    }
}

pub fn find(data_dirs: &[PathBuf]) -> Option<LegacyApp> {
    data_dirs
        .iter()
        .filter_map(|dir| recorded_path(&dir.join(BRIDGE_FILE)))
        .find(|path| is_cryodb(path))
        .map(|path| LegacyApp { path })
}

fn recorded_path(file: &Path) -> Option<PathBuf> {
    let text = read_limited(file, BRIDGE_LIMIT)?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let path = PathBuf::from(value.get("cryodb")?.as_str()?);
    path.is_absolute().then_some(path)
}

fn read_limited(file: &Path, limit: u64) -> Option<String> {
    let mut text = String::new();
    std::fs::File::open(file)
        .ok()?
        .take(limit + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() as u64 <= limit).then_some(text)
}

pub fn is_cryodb(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || runs_from(path) {
        return false;
    }
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    if cfg!(target_os = "macos") {
        meta.is_dir()
            && name.eq_ignore_ascii_case("CryoDB.app")
            && bundle_id(path).as_deref() == Some(BUNDLE_ID)
    } else if cfg!(windows) {
        meta.is_file() && name.eq_ignore_ascii_case("cryodb.exe") && starts_with(path, b"MZ", 0)
    } else {
        let lower = name.to_ascii_lowercase();
        meta.is_file()
            && lower.starts_with("cryodb")
            && lower.ends_with(".appimage")
            && starts_with(path, b"\x7fELF", 0)
            && starts_with(path, b"AI\x02", 8)
    }
}

fn runs_from(path: &Path) -> bool {
    let Ok(target) = path.canonicalize() else {
        return true;
    };
    let current = [
        std::env::current_exe().ok(),
        std::env::var_os("APPIMAGE").map(PathBuf::from),
    ];
    current
        .into_iter()
        .flatten()
        .filter_map(|exe| exe.canonicalize().ok())
        .any(|exe| exe.starts_with(&target))
}

fn starts_with(path: &Path, magic: &[u8], offset: usize) -> bool {
    let mut head = vec![0; offset + magic.len()];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_ok()
        && &head[offset..] == magic
}

fn bundle_id(bundle: &Path) -> Option<String> {
    let plist = read_limited(&bundle.join("Contents/Info.plist"), PLIST_LIMIT)?;
    let after = plist.split_once("<key>CFBundleIdentifier</key>")?.1;
    let value = after.trim_start().strip_prefix("<string>")?;
    Some(value.split_once("</string>")?.0.trim().to_string())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("cryo-legacy-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn appimage(path: &Path) {
        let mut bytes = b"\x7fELF\x02\x01\x01\x00AI\x02".to_vec();
        bytes.resize(64, 0);
        std::fs::write(path, bytes).unwrap();
    }

    fn record(data: &Path, app: &Path) {
        let body = serde_json::json!({
            "cryodb": app.to_string_lossy(),
            "cryodb_version": "0.6.0",
            "cryo": null,
        });
        std::fs::write(data.join(BRIDGE_FILE), body.to_string()).unwrap();
    }

    #[test]
    fn finds_the_appimage_the_bridge_recorded() {
        let dir = Dir::new("found");
        let app = dir.0.join("cryodb-linux-x64.AppImage");
        appimage(&app);
        record(&dir.0, &app);
        let found = find(&[dir.0.join("missing"), dir.0.clone()]).unwrap();
        assert_eq!(found.path(), app);
    }

    #[test]
    fn ignores_anything_that_is_not_a_cryodb_appimage() {
        let dir = Dir::new("other");
        let notes = dir.0.join("cryodb-notes.AppImage");
        std::fs::write(&notes, b"plain text, not an AppImage").unwrap();
        record(&dir.0, &notes);
        assert_eq!(find(std::slice::from_ref(&dir.0)), None);

        let other = dir.0.join("Other.AppImage");
        appimage(&other);
        record(&dir.0, &other);
        assert_eq!(find(std::slice::from_ref(&dir.0)), None);

        record(&dir.0, &dir.0);
        assert_eq!(find(std::slice::from_ref(&dir.0)), None);
    }

    #[test]
    fn ignores_links_and_relative_paths() {
        let dir = Dir::new("links");
        let app = dir.0.join("cryodb.AppImage");
        appimage(&app);
        let link = dir.0.join("cryodb-link.AppImage");
        std::os::unix::fs::symlink(&app, &link).unwrap();
        record(&dir.0, &link);
        assert_eq!(find(std::slice::from_ref(&dir.0)), None);

        let body = serde_json::json!({ "cryodb": "cryodb.AppImage" });
        std::fs::write(dir.0.join(BRIDGE_FILE), body.to_string()).unwrap();
        assert_eq!(find(std::slice::from_ref(&dir.0)), None);
    }

    #[test]
    fn never_offers_the_running_program() {
        let exe = std::env::current_exe().unwrap();
        assert!(runs_from(&exe));
        assert!(runs_from(exe.parent().unwrap()));
    }

    #[test]
    fn reads_the_bundle_identifier() {
        let dir = Dir::new("plist");
        let bundle = dir.0.join("CryoDB.app");
        std::fs::create_dir_all(bundle.join("Contents")).unwrap();
        std::fs::write(
            bundle.join("Contents/Info.plist"),
            "<dict>\n  <key>CFBundleIdentifier</key><string>dev.znxr.cryodb</string>\n</dict>",
        )
        .unwrap();
        assert_eq!(bundle_id(&bundle).as_deref(), Some(BUNDLE_ID));
    }
}
