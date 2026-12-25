use std::ops::Range;

use domain::{DriverKind, QueryLanguage};
use engine::edits::string_literal;
use gpui::{Focusable, KeyDownEvent, Subscription};
use ui::{TextInputEvent, prelude::*};

use crate::{QueryItem, execution::RunStage, target::RunScope};

pub(crate) struct ParamPrompt {
    pub fields: Vec<(String, Entity<TextInput>)>,
    pub scope: RunScope,
    pub explain: bool,
    _subscriptions: Vec<Subscription>,
}

#[derive(Default)]
pub(crate) struct Bound {
    pub sql: String,
    base: usize,
    edits: Vec<(Range<usize>, Range<usize>)>,
}

impl Bound {
    pub(crate) fn document_offset(&self, offset: usize) -> usize {
        for (source, bound) in self.edits.iter().rev() {
            if offset >= bound.end {
                return self.base + source.end + offset - bound.end;
            }
            if offset >= bound.start {
                return self.base + source.start;
            }
        }
        self.base + offset
    }
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
}

fn skip_quoted(bytes: &[u8], start: usize, close: u8, backslash: bool) -> usize {
    let mut index = start;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' if backslash => index += 2,
            byte if byte == close => {
                if bytes.get(index + 1) != Some(&close) {
                    return index + 1;
                }
                index += 2;
            }
            _ => index += 1,
        }
    }
    bytes.len()
}

fn dollar_quote_end(sql: &str, start: usize) -> Option<usize> {
    let tag = sql[start + 1..].find('$')? + start + 2;
    let delimiter = &sql[start..tag];
    let name = &delimiter.as_bytes()[1..delimiter.len() - 1];
    if !name.iter().all(|byte| is_word(*byte)) || name.first().is_some_and(u8::is_ascii_digit) {
        return None;
    }
    Some(
        sql[tag..]
            .find(delimiter)
            .map_or(sql.len(), |end| tag + end + delimiter.len()),
    )
}

fn starts_param(bytes: &[u8], colon: usize) -> bool {
    if !bytes
        .get(colon + 1)
        .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
    {
        return false;
    }
    match colon.checked_sub(1).map(|index| bytes[index]) {
        Some(b'[') => {
            let before = &bytes[..colon - 1];
            !before.last().is_some_and(|byte| is_word(*byte))
                || before
                    .len()
                    .checked_sub(5)
                    .is_some_and(|start| before[start..].eq_ignore_ascii_case(b"array"))
        }
        Some(byte) => !is_word(byte) && !matches!(byte, b':' | b')' | b']' | b'\'' | b'"' | b'`'),
        None => true,
    }
}

pub(crate) fn find_params(driver: DriverKind, sql: &str) -> Vec<Range<usize>> {
    let bytes = sql.as_bytes();
    let mysql = matches!(driver, DriverKind::MySql | DriverKind::MariaDb);
    let backslash = mysql || driver == DriverKind::ClickHouse;
    let mut found = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let rest = &bytes[index..];
        let line_end = || sql[index..].find('\n').map_or(sql.len(), |end| index + end);
        index = match bytes[index] {
            b'-' if rest.starts_with(b"--") => line_end(),
            b'#' if mysql => line_end(),
            b'/' if rest.starts_with(b"/*") => sql[index + 2..]
                .find("*/")
                .map_or(sql.len(), |end| index + end + 4),
            b'\'' => {
                let escaped = index > 0
                    && bytes[index - 1].eq_ignore_ascii_case(&b'e')
                    && !index
                        .checked_sub(2)
                        .is_some_and(|before| is_word(bytes[before]));
                skip_quoted(bytes, index + 1, b'\'', backslash || escaped)
            }
            b'"' => skip_quoted(bytes, index + 1, b'"', backslash),
            b'`' => skip_quoted(bytes, index + 1, b'`', false),
            b'[' if driver == DriverKind::SqlServer => skip_quoted(bytes, index + 1, b']', false),
            b'$' if !mysql && !(index > 0 && is_word(bytes[index - 1])) => {
                dollar_quote_end(sql, index).unwrap_or(index + 1)
            }
            b':' if starts_param(bytes, index) => {
                let end = rest[1..]
                    .iter()
                    .position(|byte| !is_word(*byte))
                    .map_or(sql.len(), |length| index + 1 + length);
                found.push(index..end);
                end
            }
            _ => index + 1,
        };
    }
    found
}

fn is_number(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, "0"));
    let numeric = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    numeric(whole) && numeric(fraction) && (whole == "0" || !whole.starts_with('0'))
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

fn param_literal(driver: DriverKind, input: &str) -> String {
    let text = input.trim();
    if text.eq_ignore_ascii_case("null") {
        return String::from("NULL");
    }
    if text.eq_ignore_ascii_case("true") || text.eq_ignore_ascii_case("false") {
        let flag = text.eq_ignore_ascii_case("true");
        return engine::edits::value_literal(driver, &domain::Value::Bool(flag));
    }
    if is_number(text) {
        return if text.starts_with('-') {
            format!("({text})")
        } else {
            text.to_string()
        };
    }
    if driver == DriverKind::Cassandra && is_uuid(text) {
        return text.to_string();
    }
    match text
        .strip_prefix('\'')
        .and_then(|text| text.strip_suffix('\''))
    {
        Some(quoted) => string_literal(driver, &quoted.replace("''", "'")),
        None => string_literal(driver, input),
    }
}

pub(crate) fn bind(
    driver: DriverKind,
    sql: &str,
    base: usize,
    value: impl Fn(&str) -> Option<String>,
) -> Bound {
    let mut bound = Bound {
        base,
        ..Bound::default()
    };
    let mut last = 0;
    for range in find_params(driver, sql) {
        let Some(value) = value(&sql[range.start + 1..range.end]) else {
            continue;
        };
        bound.sql.push_str(&sql[last..range.start]);
        let start = bound.sql.len();
        bound.sql.push_str(&param_literal(driver, &value));
        last = range.end;
        bound.edits.push((range, start..bound.sql.len()));
    }
    bound.sql.push_str(&sql[last..]);
    bound
}

impl QueryItem {
    pub(crate) fn bind_params(
        &mut self,
        range: Range<usize>,
        stage: RunStage,
        scope: RunScope,
        explain: bool,
        cx: &mut Context<Self>,
    ) -> Option<Bound> {
        let sql = self.document.doc.text[range.clone()].to_string();
        let driver = self
            .session
            .read(cx)
            .connection(self.document.doc.connection)
            .map(|connection| connection.driver)
            .filter(|driver| {
                matches!(
                    driver.info().language,
                    QueryLanguage::Sql | QueryLanguage::Cql
                )
            });
        let Some(driver) = driver.filter(|_| crate::editor_settings(cx).query_parameters) else {
            return Some(Bound {
                sql,
                base: range.start,
                edits: Vec::new(),
            });
        };
        let mut names: Vec<String> = Vec::new();
        for param in find_params(driver, &sql) {
            let name = &sql[param.start + 1..param.end];
            if !names.iter().any(|known| known == name) {
                names.push(name.to_string());
            }
        }
        if stage == RunStage::Asked && !names.is_empty() {
            self.ask_params(names, scope, explain, cx);
            return None;
        }
        Some(bind(driver, &sql, range.start, |name| {
            self.param_values.get(name).cloned()
        }))
    }

    fn ask_params(
        &mut self,
        names: Vec<String>,
        scope: RunScope,
        explain: bool,
        cx: &mut Context<Self>,
    ) {
        let mut subscriptions = Vec::new();
        let fields: Vec<_> = names
            .into_iter()
            .map(|name| {
                let last = self.param_values.get(&name).cloned().unwrap_or_default();
                let input = cx.new(|cx| {
                    TextInput::new(cx)
                        .compact()
                        .mono()
                        .placeholder(t("Value"))
                        .with_text_selected(last)
                });
                subscriptions.push(cx.subscribe(&input, |item, _, event, cx| {
                    if matches!(event, TextInputEvent::Submitted) {
                        item.submit_params(cx);
                    }
                }));
                (name, input)
            })
            .collect();
        self.pending_focus = fields.first().map(|(_, input)| input.focus_handle(cx));
        self.params = Some(ParamPrompt {
            fields,
            scope,
            explain,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    pub(crate) fn submit_params(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.params.take() else {
            return;
        };
        for (name, input) in prompt.fields {
            let value = input.read(cx).text().to_string();
            self.param_values.insert(name, value);
        }
        self.pending_focus = Some(self.focus_handle.clone());
        if prompt.explain {
            self.explain_stage(RunStage::Filled, cx);
        } else {
            self.start_run(prompt.scope, RunStage::Filled, cx);
        }
        cx.notify();
    }

    pub(crate) fn cancel_params(&mut self, cx: &mut Context<Self>) {
        if self.params.take().is_some() {
            self.pending_focus = Some(self.focus_handle.clone());
            cx.notify();
        }
    }

    fn params_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => self.cancel_params(cx),
            "tab" => {
                let Some(prompt) = self.params.as_ref() else {
                    return;
                };
                let count = prompt.fields.len();
                let step = if event.keystroke.modifiers.shift {
                    count - 1
                } else {
                    1
                };
                let current = prompt
                    .fields
                    .iter()
                    .position(|(_, input)| input.read(cx).is_focused(window))
                    .unwrap_or(0);
                prompt.fields[(current + step) % count]
                    .1
                    .read(cx)
                    .focus(window);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    pub(crate) fn render_params(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let prompt = self.params.as_ref()?;
        let colors = cx.theme().colors;
        let fields = prompt.fields.iter().map(|(name, input)| {
            h_flex()
                .gap_2()
                .child(
                    Label::new(format!(":{name}"))
                        .size(LabelSize::Small)
                        .mono()
                        .color(Color::Accent),
                )
                .child(div().w(rems_from_px(180.)).child(input.clone()))
        });
        Some(
            v_flex()
                .id("query-params")
                .on_key_down(cx.listener(Self::params_key))
                .w_full()
                .flex_none()
                .px_3()
                .py_2()
                .gap_2()
                .bg(colors.surface)
                .border_b_1()
                .border_color(colors.border_variant)
                .child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .items_start()
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .flex_wrap()
                                .gap_x_4()
                                .gap_y_2()
                                .children(fields),
                        )
                        .child(
                            Button::new("params-cancel", t("Cancel"))
                                .size(ButtonSize::Compact)
                                .style(ButtonStyle::Ghost)
                                .on_click(cx.listener(|this, _, _, cx| this.cancel_params(cx))),
                        )
                        .child(
                            Button::new(
                                "params-run",
                                if prompt.explain { t("Explain") } else { t("Run") },
                            )
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Filled)
                            .icon(IconName::Play)
                            .on_click(cx.listener(|this, _, _, cx| this.submit_params(cx))),
                        ),
                )
                .child(
                    Label::new(t(
                        "Text is quoted for you. Numbers, true, false and null go in as they are; write '123' to send a number as text.",
                    ))
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(driver: DriverKind, sql: &str) -> Vec<&str> {
        find_params(driver, sql)
            .into_iter()
            .map(|range| &sql[range.start + 1..range.end])
            .collect()
    }

    #[test]
    fn finds_parameters_only_in_code() {
        let sql = "SELECT a::text, 'x :no', \":no\", $$ :no $$, $t$ :no $t$ -- :no\n/* :no */ FROM t WHERE id = :id AND b IN (:b,:c_1)";
        assert_eq!(names(DriverKind::Postgres, sql), ["id", "b", "c_1"]);
        assert!(
            names(
                DriverKind::Postgres,
                "SELECT arr[1:n], arr[:n], arr[a:b], x := y"
            )
            .is_empty()
        );
        assert_eq!(
            names(DriverKind::Postgres, "SELECT ARRAY[:a, :b]"),
            ["a", "b"]
        );
        assert!(names(DriverKind::DuckDb, "SELECT {'a':b, c:d}").is_empty());
        assert!(names(DriverKind::ClickHouse, "SELECT {id:UInt32}").is_empty());
        assert_eq!(names(DriverKind::MySql, "SELECT 1 # :no\n, :id"), ["id"]);
        assert_eq!(names(DriverKind::SqlServer, "SELECT [a :no], :id"), ["id"]);
    }

    #[test]
    fn backslashes_follow_each_engine() {
        let sql = r"SELECT 'C:\', :a, 'x'";
        assert_eq!(names(DriverKind::Postgres, sql), ["a"]);
        assert!(names(DriverKind::MySql, r"SELECT 'it\' :no'").is_empty());
        assert!(names(DriverKind::Postgres, r"SELECT E'it\' :no'").is_empty());
    }

    #[test]
    fn values_become_safe_literals() {
        let literal = |value| param_literal(DriverKind::Postgres, value);
        assert_eq!(literal("42"), "42");
        assert_eq!(literal("-4.5"), "(-4.5)");
        assert_eq!(literal("007"), "'007'");
        assert_eq!(literal("1e9; DROP TABLE t"), "'1e9; DROP TABLE t'");
        assert_eq!(literal("NULL"), "NULL");
        assert_eq!(literal("'42'"), "'42'");
        assert_eq!(literal("O'Brien"), "'O''Brien'");
        assert_eq!(literal("' OR 1=1 --"), "''' OR 1=1 --'");
        assert_eq!(literal("'a' OR 'b'"), "'a'' OR ''b'");
        assert_eq!(
            param_literal(DriverKind::MySql, "\\' OR 1"),
            "'\\\\'' OR 1'"
        );
        assert_eq!(literal(""), "''");
    }

    #[test]
    fn offsets_point_back_to_the_document() {
        let sql = "SELECT :a, :bb, oops";
        let bound = bind(DriverKind::Sqlite, sql, 10, |name| Some(name.repeat(4)));
        assert_eq!(bound.sql, "SELECT 'aaaa', 'bbbbbbbb', oops");
        let at = |text: &str| bound.document_offset(bound.sql.find(text).unwrap_or_default());
        assert_eq!(at("SELECT"), 10);
        assert_eq!(at("aaa"), 10 + sql.find(":a").unwrap_or_default());
        assert_eq!(at("oops"), 10 + sql.find("oops").unwrap_or_default());
        assert_eq!(bound.document_offset(bound.sql.len()), 10 + sql.len());
    }

    #[test]
    fn values_are_not_searched_for_parameters() {
        let bound = bind(DriverKind::Sqlite, "SELECT :a, :b", 0, |name| {
            Some(if name == "a" { ":b" } else { "1" }.to_string())
        });
        assert_eq!(bound.sql, "SELECT ':b', 1");
    }
}
