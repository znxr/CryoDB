use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::{LoadIssue, LoadIssueKind, Loaded, StorageError};

pub(crate) struct Decoded<T> {
    pub(crate) value: T,
    pub(crate) skipped: usize,
}

impl<T> Decoded<T> {
    pub(crate) fn complete(value: T) -> Self {
        Self { value, skipped: 0 }
    }
}

#[derive(Serialize)]
struct Envelope<'a, T: Serialize> {
    version: u32,
    #[serde(flatten)]
    body: &'a T,
}

pub(crate) fn decode_serde<T: DeserializeOwned>(value: Value) -> Result<Decoded<T>, String> {
    serde_json::from_value(value)
        .map(Decoded::complete)
        .map_err(|error| error.to_string())
}

pub(crate) fn decode_map<T: DeserializeOwned>(mut value: Value) -> Result<Decoded<T>, String> {
    if let Value::Object(map) = &mut value {
        map.remove("version");
    }
    decode_serde(value)
}

pub(crate) fn decode_items<T: DeserializeOwned>(items: Vec<Value>) -> (Vec<T>, usize) {
    let total = items.len();
    let decoded: Vec<T> = items
        .into_iter()
        .filter_map(|item| serde_json::from_value(item).ok())
        .collect();
    let skipped = total - decoded.len();
    (decoded, skipped)
}

#[cfg(test)]
pub(crate) fn load<T>(path: &Path, version: u32) -> Loaded<T>
where
    T: DeserializeOwned + Serialize + Default,
{
    load_with(path, version, decode_serde)
}

pub(crate) fn load_with<T>(
    path: &Path,
    version: u32,
    decode: impl FnOnce(Value) -> Result<Decoded<T>, String>,
) -> Loaded<T>
where
    T: Serialize + Default,
{
    let contents = match fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Loaded::clean(T::default());
        }
        Err(error) => {
            return issue(
                path,
                LoadIssueKind::Unreadable {
                    message: error.to_string(),
                },
                None,
            );
        }
    };

    let value: Value = match serde_json::from_str(&contents) {
        Ok(value @ Value::Object(_)) => value,
        Ok(_) => return corrupt(path, "expected a JSON object"),
        Err(error) => return corrupt(path, error),
    };
    drop(contents);

    let found = match value.get("version") {
        None => 1,
        Some(found) => match found.as_u64() {
            Some(found) => found,
            None => return corrupt(path, "\"version\" is not an integer"),
        },
    };
    if found > u64::from(version) {
        let backup = backup(path, &format!("v{found}.bak"));
        return issue(
            path,
            LoadIssueKind::UnsupportedVersion {
                found,
                supported: version,
            },
            backup,
        );
    }

    match decode(value) {
        Err(message) => corrupt(path, message),
        Ok(Decoded { value, skipped: 0 }) => Loaded::clean(value),
        Ok(Decoded { value, skipped }) => {
            let backup = backup(path, "bak");
            let _ = save(path, version, &value);
            Loaded {
                value,
                issue: Some(LoadIssue {
                    path: path.to_path_buf(),
                    kind: LoadIssueKind::PartiallyRecovered { skipped },
                    backup,
                }),
            }
        }
    }
}

fn corrupt<T: Default>(path: &Path, message: impl ToString) -> Loaded<T> {
    let backup = backup(path, "bak");
    issue(
        path,
        LoadIssueKind::Corrupt {
            message: message.to_string(),
        },
        backup,
    )
}

fn issue<T: Default>(path: &Path, kind: LoadIssueKind, backup: Option<PathBuf>) -> Loaded<T> {
    Loaded {
        value: T::default(),
        issue: Some(LoadIssue {
            path: path.to_path_buf(),
            kind,
            backup,
        }),
    }
}

pub(crate) fn backup(path: &Path, suffix: &str) -> Option<PathBuf> {
    let target = sibling(path, |name| format!("{name}.{suffix}"));
    fs::rename(path, &target).ok().map(|()| target)
}

pub(crate) fn encode<T: Serialize>(
    path: &Path,
    version: u32,
    body: &T,
) -> Result<Vec<u8>, StorageError> {
    let mut bytes = serde_json::to_vec_pretty(&Envelope { version, body })
        .map_err(|error| StorageError::encode(path, error))?;
    bytes.push(b'\n');
    Ok(bytes)
}

pub(crate) fn save<T: Serialize>(path: &Path, version: u32, body: &T) -> Result<(), StorageError> {
    let bytes = encode(path, version, body)?;
    write_atomic(path, &bytes).map_err(|error| StorageError::io(path, error))
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = sibling(path, |name| {
        format!(".{name}.tmp.{}.{sequence}", std::process::id())
    });
    let result = write_file(&temp, bytes).and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn write_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = create_private(path, false)?;
    file.write_all(bytes)?;
    file.sync_all()
}

pub(crate) fn create_private(path: &Path, append: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true);
    if append {
        options.append(true);
    } else {
        options.write(true).truncate(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn sibling(path: &Path, name: impl FnOnce(&str) -> String) -> PathBuf {
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("document");
    path.with_file_name(name(file_name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use serde::Deserialize;

    #[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
    #[serde(default)]
    struct Sample {
        name: String,
        count: u32,
    }

    #[test]
    fn missing_file_yields_defaults_without_issue() {
        let dir = TempDir::new();
        let loaded: Loaded<Sample> = load(&dir.path().join("missing.json"), 1);
        assert_eq!(loaded, Loaded::clean(Sample::default()));
    }

    #[test]
    fn roundtrip_writes_version_field() {
        let dir = TempDir::new();
        let path = dir.path().join("nested").join("sample.json");
        let sample = Sample {
            name: "a".into(),
            count: 3,
        };
        save(&path, 2, &sample).unwrap();
        let raw: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(raw["version"], 2);
        let loaded: Loaded<Sample> = load(&path, 2);
        assert_eq!(loaded.value, sample);
        assert!(loaded.issue.is_none());
        let leftovers: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn corrupt_file_is_backed_up_and_reset() {
        let dir = TempDir::new();
        let path = dir.path().join("sample.json");
        fs::write(&path, "{ not json").unwrap();
        let loaded: Loaded<Sample> = load(&path, 1);
        assert_eq!(loaded.value, Sample::default());
        let issue = loaded.issue.unwrap();
        assert!(matches!(issue.kind, LoadIssueKind::Corrupt { .. }));
        let backup = issue.backup.unwrap();
        assert_eq!(backup, dir.path().join("sample.json.bak"));
        assert_eq!(fs::read_to_string(backup).unwrap(), "{ not json");
        assert!(!path.exists());
    }

    #[test]
    fn newer_version_is_preserved_aside() {
        let dir = TempDir::new();
        let path = dir.path().join("sample.json");
        fs::write(&path, r#"{"version": 9, "name": "future"}"#).unwrap();
        let loaded: Loaded<Sample> = load(&path, 1);
        let issue = loaded.issue.unwrap();
        assert_eq!(
            issue.kind,
            LoadIssueKind::UnsupportedVersion {
                found: 9,
                supported: 1
            }
        );
        assert_eq!(issue.backup.unwrap(), dir.path().join("sample.json.v9.bak"));
    }

    #[test]
    fn missing_version_is_treated_as_first_version() {
        let dir = TempDir::new();
        let path = dir.path().join("sample.json");
        fs::write(&path, r#"{"name": "legacy"}"#).unwrap();
        let loaded: Loaded<Sample> = load(&path, 1);
        assert_eq!(loaded.value.name, "legacy");
        assert!(loaded.issue.is_none());
    }

    #[test]
    fn decode_items_skips_bad_entries() {
        let items = vec![
            serde_json::json!({"name": "ok", "count": 1}),
            serde_json::json!({"name": 5}),
        ];
        let (decoded, skipped): (Vec<Sample>, usize) = decode_items(items);
        assert_eq!(decoded.len(), 1);
        assert_eq!(skipped, 1);
    }
}
