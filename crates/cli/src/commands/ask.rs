use serde_json::json;
use storage::Storage;

use crate::{
    args::AskArgs,
    commands::{catalog, connect, query, release},
    error::CliError,
    output::Printer,
    target::Target,
};

const SCHEMA_CHARS: usize = 8_000;

pub fn run(
    target: &Target,
    storage: &Storage,
    printer: &Printer,
    args: &AskArgs,
) -> Result<(), CliError> {
    let question = args.question.join(" ");
    if question.trim().is_empty() {
        return Err(CliError::usage(
            "Ask something, e.g. cryo ask -c shop \"top 5 customers by revenue\".",
        ));
    }
    let config = engine::ai_setup::active_config(storage).ok_or_else(|| {
        CliError::general("Cryo AI has no provider yet.")
            .with_hint("Pick one in the Cryo app: Settings › Cryo AI.")
    })?;
    let client = connect(target)?;
    let outline = catalog::load_catalog(&client, target).map(|objects| {
        let mut text = String::new();
        engine::sql_text::outline_into(&objects, "", &mut text, SCHEMA_CHARS);
        text
    });
    release(&client);
    let outline = outline?;
    let request = if outline.is_empty() {
        question.clone()
    } else {
        format!("Schema:\n{outline}\nRequest: {question}")
    };
    let sql = runtime::block_on(ai::generate_sql(
        &config,
        &request,
        target.driver().name(),
        target.read_only,
    ))
    .map_err(|error| CliError::general(format!("Cryo AI could not answer: {error}")))?;
    if !args.run {
        if printer.is_json() {
            return printer.ok(json!({ "question": question, "sql": sql }));
        }
        return printer.line(sql.trim_end());
    }
    if !target.read_only && !args.yes && !ai::is_read_only_sql(&sql) {
        return Err(CliError::usage(format!(
            "Cryo AI wrote SQL that can change data, so it was not run:\n{}",
            sql.trim_end()
        ))
        .with_hint("Review it, then add --yes to run it, or use --read-only."));
    }
    if !printer.is_structured() {
        printer.note(&sql);
    }
    query::run(
        target,
        printer,
        query::Script {
            sql,
            transaction: false,
            continue_on_error: false,
        },
    )
}
