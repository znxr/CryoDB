use std::fmt::Write;

use serde::{Deserialize, Serialize};

const MAX_COLUMNS_PER_TABLE: usize = 40;

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct SchemaColumn {
    pub name: String,
    pub data_type: String,
    #[serde(default)]
    pub nullable: bool,
    #[serde(default)]
    pub primary_key: bool,
}

impl SchemaColumn {
    pub fn new(name: impl Into<String>, data_type: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            data_type: data_type.into(),
            nullable: true,
            primary_key: false,
        }
    }

    fn render(&self) -> String {
        let mut rendered = format!("{} {}", self.name, self.data_type);
        if self.primary_key {
            rendered.push_str(" PK");
        }
        if !self.nullable && !self.primary_key {
            rendered.push_str(" NOT NULL");
        }
        rendered
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct SchemaTable {
    #[serde(default)]
    pub schema: Option<String>,
    pub name: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub row_estimate: Option<u64>,
    #[serde(default)]
    pub columns: Vec<SchemaColumn>,
}

impl SchemaTable {
    pub fn new(schema: Option<&str>, name: impl Into<String>) -> Self {
        Self {
            schema: schema.map(str::to_string),
            name: name.into(),
            ..Self::default()
        }
    }

    pub fn qualified_name(&self) -> String {
        match self.schema.as_deref().filter(|schema| !schema.is_empty()) {
            Some(schema) => format!("{schema}.{}", self.name),
            None => self.name.clone(),
        }
    }

    fn render(&self) -> String {
        let mut line = self.qualified_name();
        let mut notes = Vec::new();
        if let Some(kind) = self
            .kind
            .as_deref()
            .filter(|kind| !kind.eq_ignore_ascii_case("table"))
        {
            notes.push(kind.to_ascii_lowercase());
        }
        if let Some(rows) = self.row_estimate {
            notes.push(format!("~{} rows", compact_count(rows)));
        }
        if !notes.is_empty() {
            let _ = write!(line, " ({})", notes.join(", "));
        }
        if !self.columns.is_empty() {
            line.push_str(": ");
            let shown = self
                .columns
                .iter()
                .take(MAX_COLUMNS_PER_TABLE)
                .map(SchemaColumn::render)
                .collect::<Vec<_>>()
                .join(", ");
            line.push_str(&shown);
            if self.columns.len() > MAX_COLUMNS_PER_TABLE {
                let _ = write!(
                    line,
                    " (+{} more columns)",
                    self.columns.len() - MAX_COLUMNS_PER_TABLE
                );
            }
        }
        line
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct ForeignKey {
    pub table: String,
    pub column: String,
    pub referenced_table: String,
    pub referenced_column: String,
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct SchemaSummary {
    pub tables: Vec<SchemaTable>,
    #[serde(default)]
    pub foreign_keys: Vec<ForeignKey>,
}

impl SchemaSummary {
    pub fn is_empty(&self) -> bool {
        self.tables.is_empty()
    }

    pub fn render(&self, max_chars: usize) -> String {
        let mut output = String::new();
        let mut names_only = Vec::new();
        for table in &self.tables {
            if table.columns.is_empty() || !names_only.is_empty() {
                names_only.push(table.qualified_name());
                continue;
            }
            let line = table.render();
            if output.len() + line.len() + 1 > max_chars {
                names_only.push(table.qualified_name());
                continue;
            }
            if !output.is_empty() {
                output.push('\n');
            }
            output.push_str(&line);
        }
        if !names_only.is_empty() {
            let label = if output.is_empty() {
                "Tables: "
            } else {
                "\nOther tables: "
            };
            let mut listed = 0usize;
            let mut list = String::new();
            for name in &names_only {
                let extra = name.len() + 2;
                if output.len() + label.len() + list.len() + extra + 40 > max_chars {
                    break;
                }
                if !list.is_empty() {
                    list.push_str(", ");
                }
                list.push_str(name);
                listed += 1;
            }
            output.push_str(label);
            output.push_str(&list);
            if names_only.len() > listed {
                let _ = write!(
                    output,
                    " (+{} more, use list_tables)",
                    names_only.len() - listed
                );
            }
        }
        if !self.foreign_keys.is_empty() {
            let header = "\nForeign keys:";
            if output.len() + header.len() < max_chars {
                output.push_str(header);
                let mut shown = 0usize;
                for key in &self.foreign_keys {
                    let line = format!(
                        "\n{}.{} -> {}.{}",
                        key.table, key.column, key.referenced_table, key.referenced_column
                    );
                    if output.len() + line.len() + 32 > max_chars {
                        break;
                    }
                    output.push_str(&line);
                    shown += 1;
                }
                if shown < self.foreign_keys.len() {
                    let _ = write!(
                        output,
                        "\n(+{} more foreign keys)",
                        self.foreign_keys.len() - shown
                    );
                }
            }
        }
        output
    }
}

fn compact_count(value: u64) -> String {
    match value {
        0..1_000 => value.to_string(),
        1_000..1_000_000 => format!("{:.1}K", value as f64 / 1_000.0),
        1_000_000..1_000_000_000 => format!("{:.1}M", value as f64 / 1_000_000.0),
        _ => format!("{:.1}B", value as f64 / 1_000_000_000.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn users() -> SchemaTable {
        SchemaTable {
            schema: Some(String::from("public")),
            name: String::from("users"),
            kind: Some(String::from("TABLE")),
            row_estimate: Some(1_250_000),
            columns: vec![
                SchemaColumn {
                    name: String::from("id"),
                    data_type: String::from("bigint"),
                    nullable: false,
                    primary_key: true,
                },
                SchemaColumn {
                    name: String::from("email"),
                    data_type: String::from("text"),
                    nullable: false,
                    primary_key: false,
                },
                SchemaColumn::new("bio", "text"),
            ],
        }
    }

    #[test]
    fn tables_render_with_columns_and_estimates() {
        let summary = SchemaSummary {
            tables: vec![users(), SchemaTable::new(Some("public"), "audit_log")],
            foreign_keys: vec![ForeignKey {
                table: String::from("orders"),
                column: String::from("user_id"),
                referenced_table: String::from("users"),
                referenced_column: String::from("id"),
            }],
        };
        assert_eq!(
            summary.render(10_000),
            "public.users (~1.2M rows): id bigint PK, email text NOT NULL, bio text\nOther tables: public.audit_log\nForeign keys:\norders.user_id -> users.id"
        );
    }

    #[test]
    fn rendering_never_exceeds_the_budget_by_much_and_counts_the_rest() {
        let tables = (0..500)
            .map(|index| SchemaTable {
                name: format!("table_{index}"),
                columns: vec![
                    SchemaColumn::new("id", "integer"),
                    SchemaColumn::new("payload", "jsonb"),
                ],
                ..SchemaTable::default()
            })
            .collect();
        let rendered = SchemaSummary {
            tables,
            foreign_keys: Vec::new(),
        }
        .render(2_000);
        assert!(rendered.len() <= 2_100, "{}", rendered.len());
        assert!(rendered.contains("more, use list_tables)"));
    }

    #[test]
    fn counts_are_compacted() {
        assert_eq!(compact_count(999), "999");
        assert_eq!(compact_count(1_500), "1.5K");
        assert_eq!(compact_count(3_000_000_000), "3.0B");
    }
}
