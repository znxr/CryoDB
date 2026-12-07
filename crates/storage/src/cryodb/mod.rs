mod convert;
mod legacy;
mod read;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub(crate) use convert::query_name;
pub use read::read_snapshot;

use crate::ai_config::AiProviderConfig;
use crate::connection::StoredConnection;
use crate::history::HistoryStatus;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CryoDbSource {
    pub dir: PathBuf,
}

impl CryoDbSource {
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn locate() -> Option<Self> {
        Self::candidates()
            .into_iter()
            .find(|dir| has_data(dir))
            .map(Self::at)
    }

    pub fn candidates() -> Vec<PathBuf> {
        candidate_dirs(|key| std::env::var_os(key), windows_temp())
    }

    pub fn in_folder(dir: &Path) -> Option<Self> {
        [dir.to_path_buf(), dir.join("cryodb"), dir.join("cryosql")]
            .into_iter()
            .find(|dir| has_data(dir))
            .map(Self::at)
    }

    pub(crate) fn file(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    pub fn path(&self) -> &Path {
        &self.dir
    }
}

fn has_data(dir: &Path) -> bool {
    dir.join(legacy::CONNECTIONS_FILE).is_file() || dir.join(legacy::SETTINGS_FILE).is_file()
}

fn windows_temp() -> Option<PathBuf> {
    cfg!(windows).then(std::env::temp_dir)
}

pub fn candidate_dirs(
    env: impl Fn(&str) -> Option<OsString>,
    temp: Option<PathBuf>,
) -> Vec<PathBuf> {
    let var = |key: &str| {
        env(key)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let mut dirs = Vec::new();
    dirs.extend(var("CRYODB_CONFIG"));
    dirs.extend(var("CRYODB_CONFIG_DIR"));
    let parents: Vec<PathBuf> = var("XDG_CONFIG_HOME")
        .into_iter()
        .chain(var("HOME").map(|home| home.join(".config")))
        .chain(temp)
        .collect();
    for name in ["cryodb", "cryosql"] {
        dirs.extend(parents.iter().map(|parent| parent.join(name)));
    }
    dirs
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedConnection {
    pub connection: StoredConnection,
    pub password: Option<String>,
    pub recent_rank: Option<usize>,
    pub labels: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedAiProvider {
    pub provider: String,
    pub config: AiProviderConfig,
    pub api_key: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportedAi {
    pub active_provider: Option<String>,
    pub autocomplete_provider: Option<String>,
    pub providers: Vec<ImportedAiProvider>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedHistory {
    pub connection_label: String,
    pub started_at: i64,
    pub statement: String,
    pub status: HistoryStatus,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CryoDbSnapshot {
    pub connections: Vec<ImportedConnection>,
    pub saved_queries: Vec<String>,
    pub ai: ImportedAi,
    pub history: Vec<ImportedHistory>,
    pub history_beyond_cap: usize,
    pub unsupported_connections: usize,
    pub issues: Vec<String>,
}

impl CryoDbSnapshot {
    pub fn is_empty(&self) -> bool {
        self.connections.is_empty()
            && self.saved_queries.is_empty()
            && self.ai.providers.is_empty()
            && self.history.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn candidate_dirs_follow_cryodb_resolution_order() {
        let map: HashMap<&str, &str> = [
            ("CRYODB_CONFIG_DIR", "/explicit"),
            ("XDG_CONFIG_HOME", "/xdg"),
            ("HOME", "/home/me"),
        ]
        .into_iter()
        .collect();
        let dirs = candidate_dirs(|key| map.get(key).map(OsString::from), None);
        assert_eq!(
            dirs,
            vec![
                PathBuf::from("/explicit"),
                PathBuf::from("/xdg/cryodb"),
                PathBuf::from("/home/me/.config/cryodb"),
                PathBuf::from("/xdg/cryosql"),
                PathBuf::from("/home/me/.config/cryosql"),
            ]
        );
    }

    #[test]
    fn a_picked_folder_may_be_the_data_folder_or_its_parent() {
        let temp = crate::test_support::TempDir::new();
        let root = temp.path().to_path_buf();
        let data = root.join("cryodb");
        std::fs::create_dir_all(&data).unwrap();
        assert_eq!(CryoDbSource::in_folder(&root), None);
        std::fs::write(data.join(legacy::SETTINGS_FILE), "").unwrap();
        assert_eq!(
            CryoDbSource::in_folder(&root),
            Some(CryoDbSource::at(&data))
        );
        assert_eq!(
            CryoDbSource::in_folder(&data),
            Some(CryoDbSource::at(&data))
        );
    }

    #[test]
    fn windows_data_in_the_temp_folder_is_found_last() {
        let map: HashMap<&str, &str> = [("HOME", "C:/Users/me")].into_iter().collect();
        let dirs = candidate_dirs(
            |key| map.get(key).map(OsString::from),
            Some(PathBuf::from("C:/Users/me/AppData/Local/Temp")),
        );
        assert_eq!(
            dirs,
            vec![
                PathBuf::from("C:/Users/me/.config/cryodb"),
                PathBuf::from("C:/Users/me/AppData/Local/Temp/cryodb"),
                PathBuf::from("C:/Users/me/.config/cryosql"),
                PathBuf::from("C:/Users/me/AppData/Local/Temp/cryosql"),
            ]
        );
    }
}
