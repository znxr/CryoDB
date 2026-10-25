pub(crate) fn is_setting_name(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
}

fn is_bare_value(value: &str) -> bool {
    value.parse::<f64>().is_ok()
        || ["on", "off", "true", "false", "default"]
            .iter()
            .any(|word| value.eq_ignore_ascii_case(word))
}

pub(crate) fn mysql_session_statement(key: &str, value: &str) -> Option<String> {
    let key = key.trim();
    if !is_setting_name(key) {
        return None;
    }
    let value = value.trim();
    let rendered = if is_bare_value(value) {
        value.to_owned()
    } else {
        format!("'{}'", value.replace('\\', "\\\\").replace('\'', "''"))
    };
    Some(format!("SET SESSION {key} = {rendered}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mysql_session_options_are_quoted_safely() {
        assert_eq!(
            mysql_session_statement("sql_mode", "ANSI_QUOTES").as_deref(),
            Some("SET SESSION sql_mode = 'ANSI_QUOTES'")
        );
        assert_eq!(
            mysql_session_statement("wait_timeout", "600").as_deref(),
            Some("SET SESSION wait_timeout = 600")
        );
        assert_eq!(mysql_session_statement("x = 1; DROP TABLE t", "1"), None);
        assert_eq!(
            mysql_session_statement("time_zone", "it's").as_deref(),
            Some("SET SESSION time_zone = 'it''s'")
        );
    }
}
