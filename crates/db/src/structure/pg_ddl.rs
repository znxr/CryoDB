use domain::{ColumnDefinition, TableKind};

pub(crate) struct DdlColumn<'a> {
    pub(crate) quoted: &'a str,
    pub(crate) definition: &'a ColumnDefinition,
}

pub(crate) struct DdlTrigger<'a> {
    pub(crate) quoted: &'a str,
    pub(crate) definition: &'a str,
    pub(crate) enabled: bool,
}

pub(crate) struct PgDdl<'a> {
    pub(crate) qualified: &'a str,
    pub(crate) kind: TableKind,
    pub(crate) owner: &'a str,
    pub(crate) comment: Option<&'a str>,
    pub(crate) columns: Vec<DdlColumn<'a>>,
    pub(crate) constraints: Vec<(&'a str, &'a str)>,
    pub(crate) indexes: Vec<&'a str>,
    pub(crate) triggers: Vec<DdlTrigger<'a>>,
    pub(crate) view_definition: Option<&'a str>,
}

fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

fn role(name: &str) -> String {
    let plain = name
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_lowercase() || first == '_')
        && name
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '$');
    if plain {
        name.to_string()
    } else {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
}

impl PgDdl<'_> {
    fn body(&self) -> String {
        let name_width = self
            .columns
            .iter()
            .map(|c| c.quoted.len())
            .max()
            .unwrap_or(0);
        let type_width = self
            .columns
            .iter()
            .map(|c| c.definition.data_type.len())
            .max()
            .unwrap_or(0);
        let mut lines: Vec<String> = self
            .columns
            .iter()
            .map(|column| {
                let mut line = format!(
                    "    {:name_width$}  {:type_width$}",
                    column.quoted, column.definition.data_type
                );
                if !column.definition.nullable {
                    line.push_str("  NOT NULL");
                }
                if let Some(default) = &column.definition.default {
                    line.push_str(" DEFAULT ");
                    line.push_str(default);
                }
                line.trim_end().to_owned()
            })
            .collect();
        lines.extend(
            self.constraints
                .iter()
                .map(|(name, definition)| format!("    CONSTRAINT {name} {definition}")),
        );
        lines.join(",\n")
    }

    pub(crate) fn render(&self) -> String {
        let mut sections = Vec::new();
        match (self.kind, self.view_definition) {
            (TableKind::View, Some(definition)) => sections.push(format!(
                "CREATE OR REPLACE VIEW {} AS\n{};",
                self.qualified,
                definition.trim().trim_end_matches(';')
            )),
            (TableKind::MaterializedView, Some(definition)) => sections.push(format!(
                "CREATE MATERIALIZED VIEW {} AS\n{};",
                self.qualified,
                definition.trim().trim_end_matches(';')
            )),
            _ => sections.push(format!(
                "CREATE TABLE {} (\n{}\n);",
                self.qualified,
                self.body()
            )),
        }
        if !self.owner.is_empty() {
            let keyword = match self.kind {
                TableKind::Table => "TABLE",
                TableKind::View => "VIEW",
                TableKind::MaterializedView => "MATERIALIZED VIEW",
            };
            sections.push(format!(
                "ALTER {keyword} {} OWNER TO {};",
                self.qualified,
                role(self.owner)
            ));
        }
        let mut comments = Vec::new();
        if let Some(comment) = self.comment {
            let keyword = match self.kind {
                TableKind::Table => "TABLE",
                TableKind::View => "VIEW",
                TableKind::MaterializedView => "MATERIALIZED VIEW",
            };
            comments.push(format!(
                "COMMENT ON {keyword} {} IS {};",
                self.qualified,
                literal(comment)
            ));
        }
        for column in &self.columns {
            if let Some(comment) = &column.definition.comment {
                comments.push(format!(
                    "COMMENT ON COLUMN {}.{} IS {};",
                    self.qualified,
                    column.quoted,
                    literal(comment)
                ));
            }
        }
        if !comments.is_empty() {
            sections.push(comments.join("\n"));
        }
        if !self.indexes.is_empty() {
            sections.push(
                self.indexes
                    .iter()
                    .map(|index| format!("{};", index.trim_end_matches(';')))
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
        }
        for trigger in &self.triggers {
            sections.push(format!("{};", trigger.definition.trim_end_matches(';')));
        }
        let disabled: Vec<String> = self
            .triggers
            .iter()
            .filter(|trigger| !trigger.enabled)
            .map(|trigger| {
                format!(
                    "ALTER TABLE {} DISABLE TRIGGER {};",
                    self.qualified, trigger.quoted
                )
            })
            .collect();
        if !disabled.is_empty() {
            sections.push(disabled.join("\n"));
        }
        sections.join("\n\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owners_are_quoted_when_they_need_it() {
        assert_eq!(role("postgres"), "postgres");
        assert_eq!(role("App User"), "\"App User\"");
        assert_eq!(
            role("x; ALTER ROLE x SUPERUSER; --"),
            "\"x; ALTER ROLE x SUPERUSER; --\""
        );
        assert_eq!(role("a\"b"), "\"a\"\"b\"");
    }

    fn column(name: &str, ty: &str, nullable: bool, default: Option<&str>) -> ColumnDefinition {
        ColumnDefinition {
            position: 1,
            name: name.into(),
            data_type: ty.into(),
            nullable,
            default: default.map(Into::into),
            primary_key: false,
            unique: false,
            foreign_key: None,
            comment: None,
        }
    }

    #[test]
    fn renders_tables_like_pg_dump() {
        let id = column("id", "bigint", false, Some("nextval('t_id_seq'::regclass)"));
        let mut email = column("email", "text", true, None);
        email.comment = Some("Lower-cased.".into());
        let ddl = PgDdl {
            qualified: "public.users",
            kind: TableKind::Table,
            owner: "app",
            comment: Some("People's accounts"),
            columns: vec![
                DdlColumn {
                    quoted: "id",
                    definition: &id,
                },
                DdlColumn {
                    quoted: "email",
                    definition: &email,
                },
            ],
            constraints: vec![("users_pkey", "PRIMARY KEY (id)")],
            indexes: vec!["CREATE INDEX i ON public.users USING btree (email)"],
            triggers: vec![DdlTrigger {
                quoted: "trg",
                definition: "CREATE TRIGGER trg BEFORE INSERT ON public.users FOR EACH ROW EXECUTE FUNCTION f()",
                enabled: false,
            }],
            view_definition: None,
        }
        .render();
        assert!(ddl.starts_with("CREATE TABLE public.users (\n    id     bigint  NOT NULL DEFAULT nextval('t_id_seq'::regclass),\n    email  text,\n    CONSTRAINT users_pkey PRIMARY KEY (id)\n);"), "{ddl}");
        assert!(ddl.contains("ALTER TABLE public.users OWNER TO app;"));
        assert!(ddl.contains("COMMENT ON TABLE public.users IS 'People''s accounts';"));
        assert!(ddl.contains("COMMENT ON COLUMN public.users.email IS 'Lower-cased.';"));
        assert!(ddl.contains("CREATE INDEX i ON public.users USING btree (email);"));
        assert!(ddl.ends_with("ALTER TABLE public.users DISABLE TRIGGER trg;"));
    }

    #[test]
    fn renders_views_from_their_definition() {
        let ddl = PgDdl {
            qualified: "public.v",
            kind: TableKind::View,
            owner: "",
            comment: None,
            columns: Vec::new(),
            constraints: Vec::new(),
            indexes: Vec::new(),
            triggers: Vec::new(),
            view_definition: Some(" SELECT 1 AS one;"),
        }
        .render();
        assert_eq!(ddl, "CREATE OR REPLACE VIEW public.v AS\nSELECT 1 AS one;");
    }
}
