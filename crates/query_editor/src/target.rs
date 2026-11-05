use std::ops::Range;

use domain::QueryLanguage;
use session::db;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum RunScope {
    Current,
    All,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum TargetKind {
    Selection,
    Statement,
    All,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct RunTarget {
    pub range: Range<usize>,
    pub kind: TargetKind,
}

fn line_start(text: &str, offset: usize) -> usize {
    text.get(..offset)
        .and_then(|before| before.rfind('\n'))
        .map_or(0, |index| index + 1)
}

pub(crate) fn statement_at(
    language: QueryLanguage,
    text: &str,
    offset: usize,
) -> Option<Range<usize>> {
    let ranges: Vec<Range<usize>> = db::script_ranges(language, text)
        .into_iter()
        .map(|range| {
            let body = db::sql::strip_leading_comments(&text[range.clone()]);
            range.end - body.len()..range.end
        })
        .filter(|range| !range.is_empty())
        .collect();
    let offset = offset.min(text.len());
    let line = line_start(text, offset);
    let before = ranges.iter().rev().find(|range| range.start <= offset);
    if let Some(range) = before
        && (offset <= range.end || range.end >= line)
    {
        return Some(range.clone());
    }
    ranges
        .iter()
        .find(|range| range.start > offset)
        .or(ranges.last())
        .cloned()
}

pub(crate) fn statement_count(language: QueryLanguage, text: &str) -> usize {
    db::script_ranges(language, text).len()
}

pub(crate) fn run_target(
    language: QueryLanguage,
    text: &str,
    selection: Option<Range<usize>>,
    cursor: usize,
    scope: RunScope,
) -> Option<RunTarget> {
    if text.trim().is_empty() {
        return None;
    }
    if scope == RunScope::All {
        return Some(RunTarget {
            range: 0..text.len(),
            kind: TargetKind::All,
        });
    }
    let selected = selection.filter(|range| {
        text.get(range.clone())
            .is_some_and(|selected| !selected.trim().is_empty())
    });
    if let Some(range) = selected {
        return Some(RunTarget {
            range,
            kind: TargetKind::Selection,
        });
    }
    statement_at(language, text, cursor).map(|range| RunTarget {
        range,
        kind: TargetKind::Statement,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQL: QueryLanguage = QueryLanguage::Sql;

    fn at(text: &str, marker: &str) -> (String, usize) {
        let offset = text.find(marker).unwrap_or_default();
        (text.replacen(marker, "", 1), offset)
    }

    fn statement(text: &str) -> Option<String> {
        let (text, offset) = at(text, "|");
        statement_at(SQL, &text, offset).map(|range| text[range].to_string())
    }

    #[test]
    fn picks_the_statement_around_the_cursor() {
        assert_eq!(
            statement("SELECT 1;\nSEL|ECT 2;\nSELECT 3;").as_deref(),
            Some("SELECT 2;")
        );
        assert_eq!(
            statement("SELECT 1;|\nSELECT 2;").as_deref(),
            Some("SELECT 1;")
        );
        assert_eq!(
            statement("SELECT 1;  -- note|\nSELECT 2;").as_deref(),
            Some("SELECT 1;")
        );
    }

    #[test]
    fn blank_lines_pick_the_next_statement_or_the_last_one() {
        assert_eq!(
            statement("SELECT 1;\n|\nSELECT 2;").as_deref(),
            Some("SELECT 2;")
        );
        assert_eq!(
            statement("SELECT 1;\nSELECT 2;\n\n|").as_deref(),
            Some("SELECT 2;")
        );
        assert_eq!(statement("  |  "), None);
        assert_eq!(
            statement("SELECT 1;\n-- next| one\nSELECT 2;").as_deref(),
            Some("SELECT 2;")
        );
    }

    #[test]
    fn semicolons_in_strings_comments_and_dollar_quotes_do_not_split() {
        assert_eq!(
            statement("SELECT 'a;b' /* ; */ |FROM t; SELECT 2").as_deref(),
            Some("SELECT 'a;b' /* ; */ FROM t;")
        );
        assert_eq!(
            statement("DO $$ BEGIN PERFORM 1; |END $$;\nSELECT 2;").as_deref(),
            Some("DO $$ BEGIN PERFORM 1; END $$;")
        );
    }

    #[test]
    fn mysql_delimiter_blocks_run_as_one_statement() {
        let text = "DELIMITER //\nCREATE PROCEDURE p() BEGIN SELECT 1; |SELECT 2; END //\nDELIMITER ;\nSELECT 3;";
        assert_eq!(
            statement(text).as_deref(),
            Some("CREATE PROCEDURE p() BEGIN SELECT 1; SELECT 2; END")
        );
    }

    #[test]
    fn redis_runs_the_command_on_the_cursor_line() {
        let text = "GET a\nSET b 1\n";
        let offset = text.find("SET").unwrap_or_default() + 2;
        assert_eq!(
            statement_at(QueryLanguage::RedisCommands, text, offset).map(|range| &text[range]),
            Some("SET b 1")
        );
    }

    #[test]
    fn selections_win_over_the_statement_and_keep_their_offset() {
        let text = "SELECT 1;\nSELECT 2;";
        let selection = text.find("SELECT 2").map(|start| start..start + 8);
        let target = run_target(SQL, text, selection.clone(), 0, RunScope::Current);
        assert_eq!(
            target,
            selection.map(|range| RunTarget {
                range,
                kind: TargetKind::Selection,
            })
        );
        let blank = run_target(SQL, "SELECT 1;  ", Some(9..11), 0, RunScope::Current);
        assert_eq!(blank.map(|target| target.kind), Some(TargetKind::Statement));
    }

    #[test]
    fn run_all_covers_the_document() {
        let text = "SELECT 1;\nSELECT 2;";
        assert_eq!(
            run_target(SQL, text, Some(0..3), 0, RunScope::All),
            Some(RunTarget {
                range: 0..text.len(),
                kind: TargetKind::All,
            })
        );
        assert_eq!(run_target(SQL, " \n ", None, 0, RunScope::All), None);
        assert_eq!(statement_count(SQL, text), 2);
    }
}
