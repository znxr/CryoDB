use std::{
    borrow::Cow,
    sync::{Arc, Mutex},
    time::Instant,
};

use engine::sql_tokens::{TokenKind, tokens};
use rustyline::{
    CompletionType, Config, Context, Editor, Helper,
    completion::{Completer, Pair},
    error::ReadlineError,
    highlight::{CmdKind, Highlighter},
    hint::Hinter,
    history::DefaultHistory,
    validate::{ValidationContext, ValidationResult, Validator},
};
use storage::Storage;

use crate::{
    args::{DescribeArgs, DocFormat, Format, TablesArgs, TargetArgs},
    commands::{self, catalog, connect, query},
    error::CliError,
    output::Printer,
    target::{Target, resolve, saved_connections},
};

const HISTORY_FILE: &str = "shell-history.txt";
const META: &[(&str, &str)] = &[
    ("\\connect", "NAME  switch to another saved connection"),
    ("\\tables", "[schema]  tables and views"),
    ("\\views", "views"),
    ("\\schemas", "schemas"),
    ("\\databases", "databases on the server"),
    ("\\describe", "TABLE  columns, keys and indexes"),
    ("\\schema", "[TABLE]  CREATE statements"),
    ("\\indexes", "[TABLE]  indexes"),
    ("\\relations", "foreign keys"),
    ("\\constraints", "[TABLE]  constraints"),
    ("\\size", "database and table sizes"),
    ("\\search", "TEXT  find objects by name"),
    ("\\explain", "SQL  query plan"),
    ("\\format", "table|json|ndjson|csv|tsv|markdown"),
    ("\\timing", "on|off  show how long statements take"),
    ("\\history", "recent statements"),
    ("\\clear", "clear the screen"),
    ("\\help", "this list"),
    ("\\exit", "leave (also \\q or Ctrl+D)"),
];

#[derive(Default)]
struct Words {
    objects: Vec<String>,
    connections: Vec<String>,
}

struct ShellHelper {
    words: Arc<Mutex<Words>>,
    color: bool,
}

impl Helper for ShellHelper {}

impl Hinter for ShellHelper {
    type Hint = String;
}

impl Validator for ShellHelper {
    fn validate(&self, ctx: &mut ValidationContext<'_>) -> rustyline::Result<ValidationResult> {
        let input = ctx.input().trim();
        if input.is_empty() || input.starts_with('\\') || ends_statement(input) {
            Ok(ValidationResult::Valid(None))
        } else {
            Ok(ValidationResult::Incomplete)
        }
    }
}

fn ends_statement(input: &str) -> bool {
    let mut quote: Option<char> = None;
    let mut last = None;
    for line in input.lines() {
        let mut chars = line.chars().peekable();
        while let Some(ch) = chars.next() {
            if let Some(open) = quote {
                if ch == open {
                    quote = None;
                }
                last = Some(ch);
                continue;
            }
            match ch {
                '\'' | '"' | '`' => quote = Some(ch),
                '-' if chars.peek() == Some(&'-') => break,
                ch if !ch.is_whitespace() => last = Some(ch),
                _ => {}
            }
        }
    }
    quote.is_none() && last == Some(';')
}

impl Highlighter for ShellHelper {
    fn highlight<'l>(&self, line: &'l str, _pos: usize) -> Cow<'l, str> {
        if !self.color || line.trim_start().starts_with('\\') {
            return Cow::Borrowed(line);
        }
        let mut out = String::with_capacity(line.len() + 32);
        let mut at = 0;
        for (range, kind) in tokens(line) {
            out.push_str(&line[at..range.start]);
            let code = match kind {
                TokenKind::Keyword => "\x1b[1;34m",
                TokenKind::Function => "\x1b[36m",
                TokenKind::Type => "\x1b[35m",
                TokenKind::String => "\x1b[32m",
                TokenKind::Number | TokenKind::Constant => "\x1b[33m",
                TokenKind::Comment => "\x1b[2m",
                TokenKind::Operator | TokenKind::Punctuation => "",
            };
            if code.is_empty() {
                out.push_str(&line[range.clone()]);
            } else {
                out.push_str(code);
                out.push_str(&line[range.clone()]);
                out.push_str("\x1b[0m");
            }
            at = range.end;
        }
        out.push_str(&line[at..]);
        Cow::Owned(out)
    }

    fn highlight_char(&self, _line: &str, _pos: usize, _kind: CmdKind) -> bool {
        self.color
    }
}

impl Completer for ShellHelper {
    type Candidate = Pair;

    fn complete(
        &self,
        line: &str,
        pos: usize,
        _: &Context<'_>,
    ) -> rustyline::Result<(usize, Vec<Pair>)> {
        let before = &line[..pos];
        let start = before
            .rfind(|ch: char| ch.is_whitespace() || matches!(ch, '(' | ',' | '='))
            .map_or(0, |ix| ix + 1);
        let word = &before[start..];
        let pair = |text: &str| Pair {
            display: text.to_string(),
            replacement: text.to_string(),
        };
        let lower = word.to_lowercase();
        let candidates: Vec<Pair> = if start == 0 && word.starts_with('\\') {
            META.iter()
                .filter(|(name, _)| name.starts_with(word))
                .map(|(name, _)| pair(name))
                .collect()
        } else if before.trim_start().starts_with("\\connect") {
            let words = self
                .words
                .lock()
                .map(|words| words.connections.clone())
                .unwrap_or_default();
            words
                .iter()
                .filter(|name| name.to_lowercase().starts_with(&lower))
                .map(|name| pair(name))
                .collect()
        } else {
            let words = self
                .words
                .lock()
                .map(|words| words.objects.clone())
                .unwrap_or_default();
            words
                .iter()
                .filter(|name| name.to_lowercase().starts_with(&lower))
                .map(|name| pair(name))
                .collect()
        };
        Ok((start, candidates))
    }
}

fn object_words(target: &Target) -> Vec<String> {
    let Ok(client) = connect(target) else {
        return Vec::new();
    };
    let mut words: Vec<String> = catalog::load_catalog(&client, target)
        .map(|objects| {
            commands::relations(&objects)
                .iter()
                .flat_map(|relation| {
                    std::iter::once(relation.object.name.to_string()).chain(
                        relation
                            .object
                            .children
                            .iter()
                            .map(|child| child.name.to_string()),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    words.sort();
    words.dedup();
    words
}

fn history_path(storage: &Storage) -> std::path::PathBuf {
    storage.dir().join(HISTORY_FILE)
}

pub fn run(args: &TargetArgs, storage: &Storage, base: &Printer) -> Result<(), CliError> {
    let mut target = resolve(args, storage)?;
    commands::share(Some(connect(&target)?));
    let words = Arc::new(Mutex::new(Words {
        objects: object_words(&target),
        connections: saved_connections(storage)
            .map(|list| list.into_iter().map(|connection| connection.name).collect())
            .unwrap_or_default(),
    }));
    let config = Config::builder()
        .completion_type(CompletionType::List)
        .auto_add_history(false)
        .build();
    let mut editor: Editor<ShellHelper, DefaultHistory> =
        Editor::with_config(config).map_err(|error| CliError::general(error.to_string()))?;
    editor.set_helper(Some(ShellHelper {
        words: words.clone(),
        color: base.color(),
    }));
    let history = history_path(storage);
    let _ = editor.load_history(&history);
    let mut printer = base.with_format(if base.format == Format::Json {
        Format::Table
    } else {
        base.format
    });
    let mut timing = false;
    base.note(&format!(
        "Connected to {} ({}). End statements with ; — \\help lists commands, \\q quits.",
        target.label,
        target.driver().name()
    ));
    loop {
        let prompt = format!("{}> ", target.label);
        let line = match editor.readline(&prompt) {
            Ok(line) => line,
            Err(ReadlineError::Interrupted) => continue,
            Err(ReadlineError::Eof) => break,
            Err(error) => {
                commands::share(None);
                return Err(CliError::general(error.to_string()));
            }
        };
        let input = line.trim();
        if input.is_empty() {
            continue;
        }
        let _ = editor.add_history_entry(input);
        let started = Instant::now();
        let result = if let Some(meta) = input.strip_prefix('\\') {
            let (name, rest) = meta.split_once(char::is_whitespace).unwrap_or((meta, ""));
            let rest = rest.trim();
            match name {
                "q" | "exit" | "quit" => break,
                "help" | "?" => {
                    for (name, help) in META {
                        let _ = printer.line(&format!("{name:<14} {help}"));
                    }
                    Ok(())
                }
                "clear" => printer.styled("\x1b[2J\x1b[H"),
                "timing" => {
                    timing = !matches!(rest, "off" | "false" | "0");
                    printer.line(if timing {
                        "Timing is on."
                    } else {
                        "Timing is off."
                    })
                }
                "format" => match <Format as clap::ValueEnum>::from_str(rest, true) {
                    Ok(format) => {
                        printer = printer.with_format(format);
                        printer.line(&format!("Output format: {rest}"))
                    }
                    Err(_) => Err(CliError::usage(
                        "Formats: table, json, ndjson, csv, tsv, markdown.",
                    )),
                },
                "connect" | "c" => {
                    let mut next = args.clone();
                    next.connection = Some(rest.to_string());
                    next.url = None;
                    next.file = None;
                    match resolve(&next, storage).and_then(|resolved| {
                        commands::share(None);
                        let client = connect(&resolved)?;
                        Ok((resolved, client))
                    }) {
                        Ok((resolved, client)) => {
                            commands::share(Some(client));
                            target = resolved;
                            if let Ok(mut words) = words.lock() {
                                words.objects = object_words(&target);
                            }
                            printer.line(&format!("Connected to {}.", target.label))
                        }
                        Err(error) => {
                            if let Ok(client) = connect(&target) {
                                commands::share(Some(client));
                            }
                            Err(error)
                        }
                    }
                }
                "tables" | "dt" => catalog::tables(
                    &target,
                    &printer,
                    &TablesArgs {
                        schema: (!rest.is_empty()).then(|| rest.to_string()),
                        no_views: false,
                    },
                ),
                "views" | "dv" => catalog::views(&target, &printer, None),
                "schemas" | "dn" => catalog::schemas(&target, &printer),
                "databases" | "l" => catalog::databases(&target, &printer),
                "describe" | "d" if !rest.is_empty() => catalog::describe(
                    &target,
                    &printer,
                    &DescribeArgs {
                        table: rest.to_string(),
                        ddl: false,
                    },
                ),
                "schema" => commands::docs::render(
                    &target,
                    &printer,
                    DocFormat::Sql,
                    (!rest.is_empty()).then_some(rest),
                    None,
                ),
                "indexes" | "di" => {
                    catalog::indexes(&target, &printer, (!rest.is_empty()).then_some(rest))
                }
                "relations" => catalog::foreign_keys(&target, &printer),
                "constraints" => {
                    catalog::constraints(&target, &printer, (!rest.is_empty()).then_some(rest))
                }
                "size" => commands::server::size(&target, &printer),
                "search" if !rest.is_empty() => commands::server::search(&target, &printer, rest),
                "explain" if !rest.is_empty() => query::explain(&target, &printer, rest),
                "history" => {
                    let entries: Vec<_> = editor.history().iter().rev().take(20).cloned().collect();
                    for (ix, entry) in entries.iter().enumerate() {
                        let _ =
                            printer.line(&format!("{:>3}  {}", ix + 1, entry.replace('\n', " ")));
                    }
                    Ok(())
                }
                other => Err(CliError::usage(format!("Unknown command \\{other}."))
                    .with_hint("\\help lists them.")),
            }
        } else {
            query::run(
                &target,
                &printer,
                query::Script {
                    sql: input.to_string(),
                    transaction: false,
                    continue_on_error: false,
                },
            )
        };
        if let Err(error) = result
            && !error.is_shown()
        {
            printer.error(&error);
        }
        if timing {
            printer.note(&format!(
                "Time: {:.1} ms",
                started.elapsed().as_secs_f64() * 1000.0
            ));
        }
    }
    let _ = editor.save_history(&history);
    commands::share(None);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statements_end_at_a_semicolon_outside_quotes() {
        assert!(ends_statement("select 1;"));
        assert!(ends_statement("select 1;  -- done"));
        assert!(!ends_statement("select ';'"));
        assert!(!ends_statement("select 1"));
        assert!(ends_statement("select\n 'a;b'\n;"));
    }
}
