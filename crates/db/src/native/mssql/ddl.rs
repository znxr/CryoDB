use domain::{ForeignKeyDefinition, ReferentialAction};

pub(crate) struct Column {
    pub(crate) name: String,
    pub(crate) data_type: String,
    pub(crate) nullable: bool,
    pub(crate) default: Option<String>,
    pub(crate) identity: Option<(String, String)>,
    pub(crate) computed: Option<String>,
}

pub(crate) struct Index {
    pub(crate) name: String,
    pub(crate) columns: Vec<String>,
    pub(crate) included: Vec<String>,
    pub(crate) unique: bool,
    pub(crate) primary: bool,
    pub(crate) constraint: bool,
    pub(crate) kind: String,
    pub(crate) filter: Option<String>,
}

pub(crate) struct Table {
    pub(crate) schema: String,
    pub(crate) name: String,
    pub(crate) columns: Vec<Column>,
    pub(crate) indexes: Vec<Index>,
    pub(crate) foreign_keys: Vec<ForeignKeyDefinition>,
    pub(crate) checks: Vec<(String, String)>,
}

fn bracket(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

fn list(names: &[String]) -> String {
    names
        .iter()
        .map(|name| bracket(name))
        .collect::<Vec<_>>()
        .join(", ")
}

fn clustering(kind: &str) -> &'static str {
    if kind.eq_ignore_ascii_case("CLUSTERED") {
        "CLUSTERED"
    } else {
        "NONCLUSTERED"
    }
}

fn qualified(raw: &str) -> String {
    match raw.split_once('.') {
        Some((schema, name)) => format!("{}.{}", bracket(schema), bracket(name)),
        None => bracket(raw),
    }
}

pub(crate) fn render(table: &Table) -> String {
    let full = format!("{}.{}", bracket(&table.schema), bracket(&table.name));
    let mut lines: Vec<String> = table
        .columns
        .iter()
        .map(|column| {
            if let Some(expression) = &column.computed {
                return format!("    {} AS {expression}", bracket(&column.name));
            }
            let mut line = format!("    {} {}", bracket(&column.name), column.data_type);
            if let Some((seed, step)) = &column.identity {
                line.push_str(&format!(" IDENTITY({seed},{step})"));
            }
            line.push_str(if column.nullable {
                " NULL"
            } else {
                " NOT NULL"
            });
            if let Some(default) = &column.default {
                line.push_str(&format!(" DEFAULT {default}"));
            }
            line
        })
        .collect();
    for index in table
        .indexes
        .iter()
        .filter(|index| index.primary || index.constraint)
    {
        lines.push(format!(
            "    CONSTRAINT {} {} {} ({})",
            bracket(&index.name),
            if index.primary {
                "PRIMARY KEY"
            } else {
                "UNIQUE"
            },
            clustering(&index.kind),
            list(&index.columns)
        ));
    }
    for (name, definition) in &table.checks {
        lines.push(format!(
            "    CONSTRAINT {} CHECK {definition}",
            bracket(name)
        ));
    }
    let mut out = vec![format!("CREATE TABLE {full} (\n{}\n);", lines.join(",\n"))];
    for index in table
        .indexes
        .iter()
        .filter(|index| !index.primary && !index.constraint)
    {
        let mut statement = format!(
            "CREATE {}{} INDEX {} ON {full} ({})",
            if index.unique { "UNIQUE " } else { "" },
            clustering(&index.kind),
            bracket(&index.name),
            list(&index.columns)
        );
        if !index.included.is_empty() {
            statement.push_str(&format!(" INCLUDE ({})", list(&index.included)));
        }
        if let Some(filter) = &index.filter {
            statement.push_str(&format!(" WHERE {filter}"));
        }
        statement.push(';');
        out.push(statement);
    }
    for key in &table.foreign_keys {
        let columns: Vec<String> = key.columns.iter().map(|name| name.to_string()).collect();
        let references: Vec<String> = key
            .references_columns
            .iter()
            .map(|name| name.to_string())
            .collect();
        let mut statement = format!(
            "ALTER TABLE {full} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({})",
            bracket(&key.name),
            list(&columns),
            qualified(&key.references_table),
            list(&references)
        );
        for (event, action) in [("DELETE", key.on_delete), ("UPDATE", key.on_update)] {
            if action != ReferentialAction::NoAction {
                statement.push_str(&format!(" ON {event} {}", action.label()));
            }
        }
        statement.push(';');
        out.push(statement);
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_render_with_keys_indexes_and_references() {
        let table = Table {
            schema: String::from("dbo"),
            name: String::from("orders"),
            columns: vec![
                Column {
                    name: String::from("id"),
                    data_type: String::from("int"),
                    nullable: false,
                    default: None,
                    identity: Some((String::from("1"), String::from("1"))),
                    computed: None,
                },
                Column {
                    name: String::from("user_id"),
                    data_type: String::from("int"),
                    nullable: true,
                    default: None,
                    identity: None,
                    computed: None,
                },
                Column {
                    name: String::from("status"),
                    data_type: String::from("nvarchar(20)"),
                    nullable: false,
                    default: Some(String::from("(N'new')")),
                    identity: None,
                    computed: None,
                },
                Column {
                    name: String::from("label"),
                    data_type: String::new(),
                    nullable: true,
                    default: None,
                    identity: None,
                    computed: Some(String::from("([status]+'!')")),
                },
            ],
            indexes: vec![
                Index {
                    name: String::from("PK_orders"),
                    columns: vec![String::from("id")],
                    included: Vec::new(),
                    unique: true,
                    primary: true,
                    constraint: false,
                    kind: String::from("CLUSTERED"),
                    filter: None,
                },
                Index {
                    name: String::from("IX_orders_user"),
                    columns: vec![String::from("user_id")],
                    included: vec![String::from("status")],
                    unique: false,
                    primary: false,
                    constraint: false,
                    kind: String::from("NONCLUSTERED"),
                    filter: Some(String::from("([user_id] IS NOT NULL)")),
                },
            ],
            foreign_keys: vec![ForeignKeyDefinition {
                name: "FK_orders_users".into(),
                columns: vec!["user_id".into()],
                references_table: "dbo.users".into(),
                references_columns: vec!["id".into()],
                on_delete: ReferentialAction::Cascade,
                on_update: ReferentialAction::NoAction,
            }],
            checks: vec![(String::from("CK_status"), String::from("([status]<>'')"))],
        };
        assert_eq!(
            render(&table),
            "CREATE TABLE [dbo].[orders] (\n    [id] int IDENTITY(1,1) NOT NULL,\n    [user_id] int NULL,\n    [status] nvarchar(20) NOT NULL DEFAULT (N'new'),\n    [label] AS ([status]+'!'),\n    CONSTRAINT [PK_orders] PRIMARY KEY CLUSTERED ([id]),\n    CONSTRAINT [CK_status] CHECK ([status]<>'')\n);\n\
             CREATE NONCLUSTERED INDEX [IX_orders_user] ON [dbo].[orders] ([user_id]) INCLUDE ([status]) WHERE ([user_id] IS NOT NULL);\n\
             ALTER TABLE [dbo].[orders] ADD CONSTRAINT [FK_orders_users] FOREIGN KEY ([user_id]) REFERENCES [dbo].[users] ([id]) ON DELETE CASCADE;"
        );
    }
}
