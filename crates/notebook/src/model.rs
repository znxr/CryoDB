use serde::{Deserialize, Serialize};

pub(crate) const MAX_CELLS: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub(crate) enum CellKind {
    #[default]
    Sql,
    Note,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub(crate) struct StoredCell {
    #[serde(default)]
    pub kind: CellKind,
    #[serde(default)]
    pub text: String,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub(crate) struct StoredNotebook {
    pub id: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<u32>,
    #[serde(default)]
    pub cells: Vec<StoredCell>,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub(crate) struct Notebooks {
    #[serde(default)]
    pub next_id: u32,
    #[serde(default)]
    pub notebooks: Vec<StoredNotebook>,
}

impl Notebooks {
    pub fn create(&mut self, connection: Option<u32>, now: i64) -> StoredNotebook {
        self.next_id = self.next_id.max(1);
        let id = self.next_id;
        self.next_id += 1;
        let notebook = StoredNotebook {
            id,
            name: format!("Notebook {id}"),
            connection,
            cells: vec![StoredCell::default()],
            updated_at: now,
        };
        self.notebooks.push(notebook.clone());
        notebook
    }

    pub fn put(&mut self, notebook: StoredNotebook) {
        self.next_id = self.next_id.max(notebook.id + 1);
        match self
            .notebooks
            .iter_mut()
            .find(|found| found.id == notebook.id)
        {
            Some(found) => *found = notebook,
            None => self.notebooks.push(notebook),
        }
    }

    pub fn remove(&mut self, id: u32) -> bool {
        let before = self.notebooks.len();
        self.notebooks.retain(|notebook| notebook.id != id);
        self.notebooks.len() != before
    }

    pub fn recent(&self) -> Vec<&StoredNotebook> {
        let mut all: Vec<&StoredNotebook> = self.notebooks.iter().collect();
        all.sort_by_key(|notebook| std::cmp::Reverse(notebook.updated_at));
        all
    }
}

pub(crate) fn markdown(notebook: &StoredNotebook) -> String {
    let mut out = format!("# {}\n", notebook.name.trim());
    for cell in &notebook.cells {
        let text = cell.text.trim();
        if text.is_empty() {
            continue;
        }
        out.push('\n');
        match cell.kind {
            CellKind::Note => out.push_str(text),
            CellKind::Sql => {
                let fence = if text.contains("```") { "````" } else { "```" };
                out.push_str(&format!("{fence}sql\n{text}\n{fence}"));
            }
        }
        out.push('\n');
    }
    out
}

pub(crate) fn file_stem(name: &str) -> String {
    let mut stem = String::new();
    for ch in name.chars() {
        if ch.is_alphanumeric() {
            stem.extend(ch.to_lowercase());
        } else if !stem.ends_with('-') && !stem.is_empty() {
            stem.push('-');
        }
    }
    let stem = stem.trim_end_matches('-');
    if stem.is_empty() {
        String::from("notebook")
    } else {
        stem.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notebooks_get_ids_and_keep_the_newest_first() {
        let mut all = Notebooks::default();
        let first = all.create(Some(3), 10);
        let mut second = all.create(None, 20);
        assert_eq!((first.id, second.id), (1, 2));
        assert_eq!(first.cells.len(), 1);
        second.name = String::from("Revenue");
        second.updated_at = 5;
        all.put(second.clone());
        assert_eq!(all.recent()[0].id, 1);
        assert_eq!(all.notebooks[1].name, "Revenue");
        assert!(all.remove(1));
        assert!(!all.remove(1));
        assert_eq!(all.create(None, 1).id, 3);
        let stored: Notebooks = serde_json::from_str("{}").unwrap_or_default();
        assert!(stored.notebooks.is_empty());
    }

    #[test]
    fn exports_read_as_markdown() {
        let notebook = StoredNotebook {
            id: 1,
            name: String::from(" Weekly report "),
            connection: None,
            cells: vec![
                StoredCell {
                    kind: CellKind::Note,
                    text: String::from("Orders by day"),
                },
                StoredCell {
                    kind: CellKind::Sql,
                    text: String::from("SELECT 1;\n"),
                },
                StoredCell::default(),
                StoredCell {
                    kind: CellKind::Sql,
                    text: String::from("SELECT '```'"),
                },
            ],
            updated_at: 0,
        };
        assert_eq!(
            markdown(&notebook),
            "# Weekly report\n\nOrders by day\n\n```sql\nSELECT 1;\n```\n\n````sql\nSELECT '```'\n````\n"
        );
        assert_eq!(file_stem("Weekly report (Q1)"), "weekly-report-q1");
        assert_eq!(file_stem("///"), "notebook");
    }
}
