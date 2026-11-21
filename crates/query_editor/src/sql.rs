use domain::QueryLanguage;
use engine::sql_format::split_indent;

pub(crate) const SNIPPETS: [(&str, &str); 3] = [
    (
        "SELECT *",
        "SELECT *\nFROM public.users\nWHERE created_at >= now() - INTERVAL '7 days'\nLIMIT 100;",
    ),
    (
        "JOIN",
        "SELECT\n    u.id,\n    u.email,\n    o.total\nFROM public.users AS u\nJOIN public.orders AS o ON o.user_id = u.id\nORDER BY o.total DESC\nLIMIT 100;",
    ),
    (
        "CTE",
        "WITH recent AS (\n    SELECT *\n    FROM public.orders\n    WHERE placed_at >= now() - INTERVAL '30 days'\n)\nSELECT\n    status,\n    count(*) AS orders\nFROM recent\nGROUP BY status;",
    ),
];

pub(crate) fn is_commented(line: &str) -> bool {
    line.trim_start().starts_with("--")
}

pub(crate) fn uncomment(line: &str) -> String {
    let (indent, rest) = split_indent(line);
    match rest.strip_prefix("-- ").or_else(|| rest.strip_prefix("--")) {
        Some(uncommented) => format!("{indent}{uncommented}"),
        None => line.to_string(),
    }
}

pub(crate) fn comment(line: &str) -> String {
    let (indent, rest) = split_indent(line);
    format!("{indent}-- {rest}")
}

pub(crate) fn toggle_comment(line: &str) -> String {
    if is_commented(line) {
        uncomment(line)
    } else {
        comment(line)
    }
}

const EXTENSIONS: [&str; 4] = ["sql", "cql", "js", "redis"];

pub(crate) const fn extension(language: QueryLanguage) -> &'static str {
    match language {
        QueryLanguage::Sql => EXTENSIONS[0],
        QueryLanguage::Cql => EXTENSIONS[1],
        QueryLanguage::MongoQuery => EXTENSIONS[2],
        QueryLanguage::RedisCommands => EXTENSIONS[3],
    }
}

pub(crate) fn split_extension(title: &str) -> (&str, Option<&str>) {
    match title.rsplit_once('.') {
        Some((stem, extension)) if EXTENSIONS.contains(&extension) => (stem, Some(extension)),
        _ => (title, None),
    }
}

pub(crate) fn file_name(title: &str, language: QueryLanguage) -> String {
    match split_extension(title) {
        (_, Some(_)) => title.to_owned(),
        (stem, None) => format!("{stem}.{}", extension(language)),
    }
}
