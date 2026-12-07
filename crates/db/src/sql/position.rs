pub(crate) fn byte_offset_of_char(text: &str, one_based_char: usize) -> usize {
    text.char_indices()
        .nth(one_based_char.saturating_sub(1))
        .map_or(text.len(), |(offset, _)| offset)
}

fn line_start(text: &str, one_based_line: usize) -> Option<usize> {
    if one_based_line <= 1 {
        return Some(0);
    }
    text.match_indices('\n')
        .nth(one_based_line - 2)
        .map(|(offset, _)| offset + 1)
}

pub(crate) fn mysql_error_offset(statement: &str, message: &str) -> Option<usize> {
    let line = message
        .rsplit_once(" at line ")
        .and_then(|(_, tail)| tail.trim().parse::<usize>().ok())?;
    let start = line_start(statement, line)?;
    let near = message
        .split_once("near '")
        .and_then(|(_, tail)| tail.rsplit_once("' at line "))
        .map(|(snippet, _)| snippet)
        .filter(|snippet| !snippet.is_empty());
    let found = near.and_then(|snippet| {
        let probe: String = snippet.chars().take(24).collect();
        statement[start..].find(probe.as_str())
    });
    Some(start + found.unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postgres_positions_count_characters() {
        let sql = "SELECT 'ñ' FORM t";
        assert_eq!(byte_offset_of_char(sql, 12), sql.find("FORM").unwrap_or(0));
        assert_eq!(byte_offset_of_char(sql, 1), 0);
        assert_eq!(byte_offset_of_char(sql, 999), sql.len());
    }

    #[test]
    fn mysql_positions_use_the_near_snippet() {
        let sql = "SELECT id\nFROM users\nWHER id = 1";
        let message = "You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'id = 1' at line 3";
        assert_eq!(mysql_error_offset(sql, message), sql.find("id = 1"));
    }

    #[test]
    fn mysql_positions_fall_back_to_the_line_start() {
        let sql = "SELECT 1\nSELEC 2";
        let message = "syntax to use near '' at line 2";
        assert_eq!(mysql_error_offset(sql, message), Some(9));
        assert_eq!(mysql_error_offset(sql, "Unknown column"), None);
    }
}
