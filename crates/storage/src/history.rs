use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::document::{backup, create_private, write_atomic};
use crate::error::{LoadIssue, LoadIssueKind, Loaded, StorageError};

pub(crate) const HISTORY_FILE: &str = "history.jsonl";
pub(crate) const HISTORY_VERSION: u32 = 1;
pub const DEFAULT_HISTORY_CAP: usize = 5000;
pub const MAX_STATEMENT_CHARS: usize = 32_768;
pub const MAX_ERROR_CHARS: usize = 4096;
const HISTORY_FORMAT: &str = "cryo-history";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HistoryStatus {
    Success,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: u32,
    pub connection_id: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,
    pub statement: String,
    pub started_at: i64,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u64>,
    pub status: HistoryStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewHistoryEntry {
    pub connection_id: u32,
    pub database: Option<String>,
    pub statement: String,
    pub started_at: i64,
    pub duration_ms: u64,
    pub rows: Option<u64>,
    pub status: HistoryStatus,
    pub error: Option<String>,
}

impl NewHistoryEntry {
    fn into_entry(self, id: u32) -> HistoryEntry {
        HistoryEntry {
            id,
            connection_id: self.connection_id,
            database: self.database,
            statement: truncate_chars(self.statement, MAX_STATEMENT_CHARS),
            started_at: self.started_at,
            duration_ms: self.duration_ms,
            rows: self.rows,
            status: self.status,
            error: self
                .error
                .map(|error| truncate_chars(error, MAX_ERROR_CHARS)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryFilter {
    pub connection_id: Option<u32>,
    pub status: Option<HistoryStatus>,
    pub text: Option<String>,
    pub before_id: Option<u32>,
    pub limit: usize,
}

impl Default for HistoryFilter {
    fn default() -> Self {
        Self::recent(100)
    }
}

impl HistoryFilter {
    pub fn recent(limit: usize) -> Self {
        Self {
            connection_id: None,
            status: None,
            text: None,
            before_id: None,
            limit,
        }
    }

    pub fn connection(mut self, connection_id: u32) -> Self {
        self.connection_id = Some(connection_id);
        self
    }

    pub fn status(mut self, status: HistoryStatus) -> Self {
        self.status = Some(status);
        self
    }

    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into()).filter(|text: &String| !text.trim().is_empty());
        self
    }

    pub fn before(mut self, id: u32) -> Self {
        self.before_id = Some(id);
        self
    }

    fn matches(&self, entry: &HistoryEntry, needle: Option<&str>) -> bool {
        self.connection_id
            .is_none_or(|id| entry.connection_id == id)
            && self.status.is_none_or(|status| entry.status == status)
            && self.before_id.is_none_or(|id| entry.id < id)
            && needle.is_none_or(|needle| {
                entry.statement.to_lowercase().contains(needle)
                    || entry
                        .error
                        .as_deref()
                        .is_some_and(|error| error.to_lowercase().contains(needle))
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct HistoryStats {
    pub entries: usize,
    pub next_id: u32,
}

#[derive(Serialize, Deserialize)]
struct Header {
    format: String,
    version: u32,
}

#[derive(Default)]
struct Scan {
    header: Option<u32>,
    valid: usize,
    invalid: usize,
    max_id: u32,
    tail: VecDeque<Vec<u8>>,
}

pub(crate) struct HistoryLog {
    path: PathBuf,
    cap: usize,
    prepared: bool,
    has_header: bool,
    entries: usize,
    next_id: u32,
    known_len: Option<u64>,
}

impl HistoryLog {
    pub(crate) fn new(path: PathBuf, cap: usize) -> Self {
        Self {
            path,
            cap: cap.max(1),
            prepared: false,
            has_header: false,
            entries: 0,
            next_id: 1,
            known_len: None,
        }
    }

    fn file_len(&self) -> Option<u64> {
        fs::metadata(&self.path).ok().map(|meta| meta.len())
    }

    fn stats(&self) -> HistoryStats {
        HistoryStats {
            entries: self.entries,
            next_id: self.next_id,
        }
    }

    fn lock(&self) -> Option<File> {
        let mut name = self.path.file_name()?.to_os_string();
        name.push(".lock");
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.path.with_file_name(name))
            .ok()?;
        file.lock().ok()?;
        Some(file)
    }

    pub(crate) fn prepare(&mut self) -> Result<Loaded<HistoryStats>, StorageError> {
        let _lock = self.lock();
        self.prepare_unlocked()
    }

    fn prepare_unlocked(&mut self) -> Result<Loaded<HistoryStats>, StorageError> {
        let scan = match self.scan(self.cap)? {
            Some(scan) => scan,
            None => {
                self.reset_counters(0, 0, false);
                return Ok(Loaded::clean(self.stats()));
            }
        };

        if let Some(found) = scan.header.filter(|found| *found > HISTORY_VERSION) {
            let backup = backup(&self.path, &format!("v{found}.bak"));
            self.reset_counters(0, 0, false);
            return Ok(Loaded {
                value: self.stats(),
                issue: Some(LoadIssue {
                    path: self.path.clone(),
                    kind: LoadIssueKind::UnsupportedVersion {
                        found: u64::from(found),
                        supported: HISTORY_VERSION,
                    },
                    backup,
                }),
            });
        }

        let mut issue = None;
        if scan.invalid > 0 {
            let target = self.path.with_file_name(format!("{HISTORY_FILE}.bak"));
            let backup = fs::copy(&self.path, &target).ok().map(|_| target);
            issue = Some(LoadIssue {
                path: self.path.clone(),
                kind: LoadIssueKind::PartiallyRecovered {
                    skipped: scan.invalid,
                },
                backup,
            });
        }

        let needs_rewrite =
            scan.invalid > 0 || scan.valid > self.cap || (scan.header.is_none() && scan.valid > 0);
        let kept = scan.tail.len();
        if needs_rewrite {
            self.rewrite(scan.tail)?;
        }
        self.reset_counters(kept, scan.max_id, kept > 0 || scan.header.is_some());
        Ok(Loaded {
            value: self.stats(),
            issue,
        })
    }

    fn reset_counters(&mut self, entries: usize, max_id: u32, has_header: bool) {
        self.prepared = true;
        self.entries = entries;
        self.has_header = has_header;
        self.next_id = self.next_id.max(max_id.saturating_add(1)).max(1);
        self.known_len = self.file_len();
    }

    fn ensure_prepared(&mut self) -> Result<(), StorageError> {
        if !self.prepared {
            self.prepare_unlocked()?;
        }
        Ok(())
    }

    fn open(&self) -> Result<Option<BufReader<File>>, StorageError> {
        match File::open(&self.path) {
            Ok(file) => Ok(Some(BufReader::new(file))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(StorageError::io(&self.path, error)),
        }
    }

    fn for_each_line(&self, mut visit: impl FnMut(&[u8])) -> Result<bool, StorageError> {
        let Some(mut reader) = self.open()? else {
            return Ok(false);
        };
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = reader
                .read_until(b'\n', &mut line)
                .map_err(|error| StorageError::io(&self.path, error))?;
            if read == 0 {
                return Ok(true);
            }
            let trimmed = line.trim_ascii();
            if !trimmed.is_empty() {
                visit(trimmed);
            }
        }
    }

    fn scan(&self, keep: usize) -> Result<Option<Scan>, StorageError> {
        let mut scan = Scan::default();
        let mut first = true;
        let found = self.for_each_line(|line| {
            if std::mem::take(&mut first)
                && let Ok(header) = serde_json::from_slice::<Header>(line)
                && header.format == HISTORY_FORMAT
            {
                scan.header = Some(header.version);
                return;
            }
            match serde_json::from_slice::<HistoryEntry>(line) {
                Ok(entry) => {
                    scan.valid += 1;
                    scan.max_id = scan.max_id.max(entry.id);
                    if scan.tail.len() == keep {
                        scan.tail.pop_front();
                    }
                    scan.tail.push_back(line.to_vec());
                }
                Err(_) => scan.invalid += 1,
            }
        })?;
        Ok(found.then_some(scan))
    }

    fn rewrite(&mut self, lines: impl IntoIterator<Item = Vec<u8>>) -> Result<(), StorageError> {
        let mut bytes = header_line(&self.path)?;
        for line in lines {
            bytes.extend_from_slice(&line);
            bytes.push(b'\n');
        }
        write_atomic(&self.path, &bytes).map_err(|error| StorageError::io(&self.path, error))?;
        self.has_header = true;
        self.known_len = self.file_len();
        Ok(())
    }

    pub(crate) fn append(&mut self, new: NewHistoryEntry) -> Result<HistoryEntry, StorageError> {
        let mut appended = self.append_batch(vec![new])?;
        appended
            .pop()
            .ok_or_else(|| StorageError::encode(&self.path, "history entry was not written"))
    }

    pub(crate) fn append_batch(
        &mut self,
        batch: Vec<NewHistoryEntry>,
    ) -> Result<Vec<HistoryEntry>, StorageError> {
        let _lock = self.lock();
        if self.prepared && self.known_len != self.file_len() {
            self.prepared = false;
        }
        self.ensure_prepared()?;
        if batch.is_empty() {
            return Ok(Vec::new());
        }
        if !self.has_header {
            self.rewrite(std::iter::empty())?;
            self.entries = 0;
        }
        let mut bytes = Vec::new();
        let mut entries = Vec::with_capacity(batch.len());
        let mut next_id = self.next_id;
        for new in batch {
            let entry = new.into_entry(next_id);
            serde_json::to_writer(&mut bytes, &entry)
                .map_err(|error| StorageError::encode(&self.path, error))?;
            bytes.push(b'\n');
            next_id = next_id.saturating_add(1);
            entries.push(entry);
        }
        create_private(&self.path, true)
            .and_then(|mut file| file.write_all(&bytes))
            .map_err(|error| StorageError::io(&self.path, error))?;
        self.known_len = self.file_len();
        self.next_id = next_id;
        self.entries += entries.len();
        if self.entries > self.cap + self.cap / 10 {
            self.compact()?;
        }
        Ok(entries)
    }

    pub(crate) fn compact(&mut self) -> Result<(), StorageError> {
        let Some(scan) = self.scan(self.cap)? else {
            return Ok(());
        };
        self.entries = scan.tail.len();
        self.rewrite(scan.tail)
    }

    pub(crate) fn query(
        &mut self,
        filter: &HistoryFilter,
    ) -> Result<Vec<HistoryEntry>, StorageError> {
        self.ensure_prepared()?;
        self.matching(filter)
    }

    pub(crate) fn matching(
        &self,
        filter: &HistoryFilter,
    ) -> Result<Vec<HistoryEntry>, StorageError> {
        let limit = filter.limit;
        if limit == 0 {
            return Ok(Vec::new());
        }
        let needle = filter
            .text
            .as_deref()
            .map(|text| text.trim().to_lowercase());
        let mut matches = VecDeque::with_capacity(limit.min(256));
        self.for_each_line(|line| {
            let Ok(entry) = serde_json::from_slice::<HistoryEntry>(line) else {
                return;
            };
            if filter.matches(&entry, needle.as_deref()) {
                if matches.len() == limit {
                    matches.pop_front();
                }
                matches.push_back(entry);
            }
        })?;
        Ok(matches.into_iter().rev().collect())
    }

    pub(crate) fn retain(
        &mut self,
        keep: impl Fn(&HistoryEntry) -> bool,
    ) -> Result<usize, StorageError> {
        let _lock = self.lock();
        self.ensure_prepared()?;
        let mut kept = Vec::new();
        let mut removed = 0;
        self.for_each_line(|line| {
            if let Ok(entry) = serde_json::from_slice::<HistoryEntry>(line) {
                if keep(&entry) {
                    kept.push(line.to_vec());
                } else {
                    removed += 1;
                }
            }
        })?;
        if removed > 0 {
            self.entries = kept.len();
            self.rewrite(kept)?;
        }
        Ok(removed)
    }
}

fn header_line(path: &Path) -> Result<Vec<u8>, StorageError> {
    let mut bytes = serde_json::to_vec(&Header {
        format: HISTORY_FORMAT.into(),
        version: HISTORY_VERSION,
    })
    .map_err(|error| StorageError::encode(path, error))?;
    bytes.push(b'\n');
    Ok(bytes)
}

pub(crate) fn truncate_chars(mut text: String, max: usize) -> String {
    if let Some((index, _)) = text.char_indices().nth(max) {
        text.truncate(index);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    fn entry(connection_id: u32, statement: &str, status: HistoryStatus) -> NewHistoryEntry {
        NewHistoryEntry {
            connection_id,
            database: None,
            statement: statement.into(),
            started_at: 1_700_000_000,
            duration_ms: 12,
            rows: Some(1),
            status,
            error: (status == HistoryStatus::Failed).then(|| "syntax error".into()),
        }
    }

    fn log(dir: &TempDir, cap: usize) -> HistoryLog {
        HistoryLog::new(dir.path().join(HISTORY_FILE), cap)
    }

    #[test]
    fn two_writers_never_reuse_an_id() {
        let dir = TempDir::new();
        let path = dir.path().join(HISTORY_FILE);
        let mut app = HistoryLog::new(path.clone(), 100);
        let mut cli = HistoryLog::new(path, 100);
        let mut ids = Vec::new();
        for index in 0..4 {
            ids.push(
                app.append(entry(1, &format!("app {index}"), HistoryStatus::Success))
                    .unwrap()
                    .id,
            );
            ids.push(
                cli.append(entry(1, &format!("cli {index}"), HistoryStatus::Success))
                    .unwrap()
                    .id,
            );
        }
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), ids.len());
    }

    #[test]
    fn appends_and_queries_newest_first() {
        let dir = TempDir::new();
        let mut history = log(&dir, 100);
        for index in 0..5 {
            history
                .append(entry(1, &format!("select {index}"), HistoryStatus::Success))
                .unwrap();
        }
        let recent = history.query(&HistoryFilter::recent(2)).unwrap();
        let statements: Vec<&str> = recent.iter().map(|e| e.statement.as_str()).collect();
        assert_eq!(statements, vec!["select 4", "select 3"]);
        assert_eq!(recent[0].id, 5);
        let older = history.query(&HistoryFilter::recent(10).before(3)).unwrap();
        assert_eq!(older.iter().map(|e| e.id).collect::<Vec<_>>(), vec![2, 1]);
    }

    #[test]
    fn filters_by_connection_status_and_text() {
        let dir = TempDir::new();
        let mut history = log(&dir, 100);
        history
            .append(entry(1, "SELECT * FROM users", HistoryStatus::Success))
            .unwrap();
        history
            .append(entry(2, "select * from Users", HistoryStatus::Failed))
            .unwrap();
        history
            .append(entry(2, "delete from orders", HistoryStatus::Cancelled))
            .unwrap();
        let by_text = history
            .query(&HistoryFilter::recent(10).text("USERS"))
            .unwrap();
        assert_eq!(by_text.len(), 2);
        let by_connection = history
            .query(&HistoryFilter::recent(10).connection(2))
            .unwrap();
        assert_eq!(by_connection.len(), 2);
        let failed = history
            .query(
                &HistoryFilter::recent(10)
                    .connection(2)
                    .status(HistoryStatus::Failed),
            )
            .unwrap();
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].error.as_deref(), Some("syntax error"));
        let by_error = history
            .query(&HistoryFilter::recent(10).text("syntax"))
            .unwrap();
        assert_eq!(by_error.len(), 1);
    }

    #[test]
    fn caps_entries_and_keeps_ids_monotonic() {
        let dir = TempDir::new();
        let mut history = log(&dir, 10);
        for index in 0..25 {
            history
                .append(entry(1, &format!("q{index}"), HistoryStatus::Success))
                .unwrap();
        }
        let mut reopened = log(&dir, 10);
        let stats = reopened.prepare().unwrap();
        assert!(stats.issue.is_none());
        assert_eq!(stats.value.entries, 10);
        assert_eq!(stats.value.next_id, 26);
        let all = reopened.query(&HistoryFilter::recent(100)).unwrap();
        assert_eq!(all.len(), 10);
        assert_eq!(all[0].statement, "q24");
        assert_eq!(all[9].statement, "q15");
        let next = reopened
            .append(entry(1, "next", HistoryStatus::Success))
            .unwrap();
        assert_eq!(next.id, 26);
    }

    #[test]
    fn corrupt_lines_are_dropped_and_original_backed_up() {
        let dir = TempDir::new();
        let path = dir.path().join(HISTORY_FILE);
        let good =
            serde_json::to_string(&entry(1, "ok", HistoryStatus::Success).into_entry(4)).unwrap();
        fs::write(&path, format!("{good}\n{{broken\n\u{0}\u{1}\n")).unwrap();
        let mut history = log(&dir, 100);
        let loaded = history.prepare().unwrap();
        let issue = loaded.issue.unwrap();
        assert_eq!(issue.kind, LoadIssueKind::PartiallyRecovered { skipped: 2 });
        assert!(issue.backup.unwrap().exists());
        assert_eq!(loaded.value.entries, 1);
        assert_eq!(loaded.value.next_id, 5);
        let contents = fs::read_to_string(&path).unwrap();
        assert!(contents.starts_with("{\"format\":\"cryo-history\""));
        assert_eq!(contents.lines().count(), 2);
    }

    #[test]
    fn retain_removes_matching_entries() {
        let dir = TempDir::new();
        let mut history = log(&dir, 100);
        history
            .append(entry(1, "a", HistoryStatus::Success))
            .unwrap();
        history
            .append(entry(2, "b", HistoryStatus::Success))
            .unwrap();
        assert_eq!(history.retain(|e| e.connection_id != 1).unwrap(), 1);
        let rest = history.query(&HistoryFilter::recent(10)).unwrap();
        assert_eq!(rest.len(), 1);
        assert_eq!(rest[0].connection_id, 2);
    }

    #[test]
    fn long_statements_are_truncated_on_char_boundaries() {
        let text = "é".repeat(MAX_STATEMENT_CHARS + 10);
        let stored = entry(1, &text, HistoryStatus::Success).into_entry(1);
        assert_eq!(stored.statement.chars().count(), MAX_STATEMENT_CHARS);
    }
}
