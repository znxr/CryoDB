use crate::params::Backend;

pub(crate) fn identifier(backend: Backend, name: &str) -> String {
    match backend {
        Backend::MySql => format!("`{}`", name.replace('`', "``")),
        Backend::Postgres | Backend::Sqlite => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

pub(crate) fn qualified(backend: Backend, schema: &str, name: &str) -> String {
    format!(
        "{}.{}",
        identifier(backend, schema),
        identifier(backend, name)
    )
}

pub(crate) fn literal(backend: Backend, value: &str) -> String {
    match backend {
        Backend::MySql => format!("'{}'", value.replace('\\', "\\\\").replace('\'', "''")),
        Backend::Postgres | Backend::Sqlite => format!("'{}'", value.replace('\'', "''")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_escape_their_quote_character() {
        assert_eq!(identifier(Backend::MySql, "we`ird"), "`we``ird`");
        assert_eq!(identifier(Backend::Postgres, "we\"ird"), "\"we\"\"ird\"");
        assert_eq!(
            qualified(Backend::Sqlite, "main", "users"),
            "\"main\".\"users\""
        );
    }

    #[test]
    fn literals_escape_quotes_and_mysql_backslashes() {
        assert_eq!(literal(Backend::Postgres, "it's"), "'it''s'");
        assert_eq!(literal(Backend::MySql, "a\\'b"), "'a\\\\''b'");
    }
}
