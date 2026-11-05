use std::ops::Range;

use domain::QueryLanguage;

use crate::sql;

fn command_lines(input: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = 0;
    for line in input.split_inclusive('\n') {
        let trimmed = line.trim();
        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            let leading = line.len() - line.trim_start().len();
            ranges.push(start + leading..start + leading + trimmed.len());
        }
        start += line.len();
    }
    ranges
}

#[cfg(feature = "mongodb")]
fn shell_commands(input: &str) -> Vec<Range<usize>> {
    crate::native::mongo_script_ranges(input)
}

#[cfg(not(feature = "mongodb"))]
fn shell_commands(input: &str) -> Vec<Range<usize>> {
    sql::statement_ranges(input)
}

pub fn script_ranges(language: QueryLanguage, input: &str) -> Vec<Range<usize>> {
    match language {
        QueryLanguage::Sql | QueryLanguage::Cql => sql::statement_ranges(input),
        QueryLanguage::MongoQuery => shell_commands(input),
        QueryLanguage::RedisCommands => command_lines(input),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(language: QueryLanguage, input: &str) -> Vec<&str> {
        script_ranges(language, input)
            .into_iter()
            .map(|range| &input[range])
            .collect()
    }

    #[test]
    fn redis_commands_are_one_per_line() {
        assert_eq!(
            texts(
                QueryLanguage::RedisCommands,
                "  GET a\n\n# note\nSET b \"x;y\"\r\n"
            ),
            ["GET a", "SET b \"x;y\""]
        );
    }

    #[test]
    fn sql_uses_the_statement_splitter() {
        assert_eq!(
            texts(QueryLanguage::Sql, "SELECT 1; SELECT ';'"),
            ["SELECT 1;", "SELECT ';'"]
        );
    }

    #[cfg(feature = "mongodb")]
    #[test]
    fn mongo_commands_follow_the_shell_splitter() {
        let script = "db.users.find({})\ndb.orders\n  .find({ total: 1 })";
        assert_eq!(
            texts(QueryLanguage::MongoQuery, script),
            ["db.users.find({})", "db.orders\n  .find({ total: 1 })"]
        );
    }
}
