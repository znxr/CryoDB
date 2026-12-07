use std::{fmt::Write as _, path::Path};

use domain::TableStructure;
use serde_json::json;

use crate::{
    args::DocFormat,
    commands::{
        catalog::{qualified, structure_json, structures},
        connect,
    },
    error::CliError,
    output::Printer,
    target::Target,
};

pub fn render(
    target: &Target,
    printer: &Printer,
    format: DocFormat,
    table: Option<&str>,
    out: Option<&Path>,
) -> Result<(), CliError> {
    let client = connect(target)?;
    let tables = structures(&client, target, table);
    crate::commands::release(&client);
    let tables = tables?;
    let title = format!("{} · {}", target.label, target.driver().name());
    let body = match format {
        DocFormat::Sql => sql(&tables),
        DocFormat::Markdown => markdown(&title, &tables),
        DocFormat::Html => html(&title, &tables),
        DocFormat::Json => serde_json::to_string_pretty(&json!({
            "connection": target.label,
            "driver": target.driver().name(),
            "tables": tables.iter().map(structure_json).collect::<Vec<_>>(),
        }))
        .map_err(|error| CliError::general(error.to_string()))?,
    };
    match out {
        Some(path) => {
            crate::output::create_private(path)
                .and_then(|mut file| std::io::Write::write_all(&mut file, body.as_bytes()))
                .map_err(|error| {
                    CliError::general(format!("Could not write {}: {error}", path.display()))
                })?;
            printer.note(&format!("Wrote {}", path.display()));
            Ok(())
        }
        None => printer.line(body.trim_end()),
    }
}

fn sql(tables: &[TableStructure]) -> String {
    let mut out = String::new();
    for table in tables {
        let ddl = table.ddl.trim();
        if ddl.is_empty() {
            continue;
        }
        out.push_str(ddl);
        if !ddl.ends_with(';') {
            out.push(';');
        }
        out.push_str("\n\n");
    }
    out
}

fn cell(text: &str) -> String {
    text.replace('|', "\\|").replace(['\n', '\r'], " ")
}

fn markdown(title: &str, tables: &[TableStructure]) -> String {
    let mut out = format!("# {}\n\n", cell(title));
    for table in tables {
        let _ = writeln!(out, "## {}\n", cell(&qualified(table)));
        if let Some(comment) = &table.comment {
            let _ = writeln!(out, "{}\n", cell(comment));
        }
        out.push_str("| Column | Type | Null | Default | Key |\n|---|---|---|---|---|\n");
        for column in &table.columns {
            let key = match (&column.foreign_key, column.primary_key) {
                (_, true) => String::from("PK"),
                (Some(reference), _) => format!("→ {}.{}", reference.table, reference.column),
                _ if column.unique => String::from("unique"),
                _ => String::new(),
            };
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} |",
                cell(&column.name),
                cell(&column.data_type),
                if column.nullable { "yes" } else { "no" },
                cell(column.default.as_deref().unwrap_or_default()),
                cell(&key)
            );
        }
        if !table.indexes.is_empty() {
            out.push_str("\n**Indexes**\n\n");
            for index in &table.indexes {
                let columns: Vec<_> = index.columns.iter().map(|name| name.as_ref()).collect();
                let _ = writeln!(
                    out,
                    "- {} ({}){}",
                    cell(&index.name),
                    cell(&columns.join(", ")),
                    if index.unique || index.primary {
                        ", unique"
                    } else {
                        ""
                    }
                );
            }
        }
        out.push('\n');
    }
    out
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            ch => out.push(ch),
        }
    }
    out
}

fn html(title: &str, tables: &[TableStructure]) -> String {
    let mut out = format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>{}</title>\
         <style>body{{font:14px system-ui,sans-serif;max-width:960px;margin:2rem auto;padding:0 1rem;color:#1c2128}}\
         table{{border-collapse:collapse;width:100%;margin:.5rem 0 1.5rem}}td,th{{border:1px solid #d0d7de;padding:4px 8px;text-align:left}}\
         th{{background:#f6f8fa}}code{{font-family:ui-monospace,monospace}}</style></head><body>\n<h1>{}</h1>\n",
        escape(title),
        escape(title)
    );
    for table in tables {
        let _ = writeln!(out, "<h2><code>{}</code></h2>", escape(&qualified(table)));
        if let Some(comment) = &table.comment {
            let _ = writeln!(out, "<p>{}</p>", escape(comment));
        }
        out.push_str("<table><tr><th>Column</th><th>Type</th><th>Null</th><th>Default</th><th>Key</th></tr>\n");
        for column in &table.columns {
            let key = match (&column.foreign_key, column.primary_key) {
                (_, true) => String::from("PK"),
                (Some(reference), _) => format!("→ {}.{}", reference.table, reference.column),
                _ if column.unique => String::from("unique"),
                _ => String::new(),
            };
            let _ = writeln!(
                out,
                "<tr><td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                escape(&column.name),
                escape(&column.data_type),
                if column.nullable { "yes" } else { "no" },
                escape(column.default.as_deref().unwrap_or_default()),
                escape(&key)
            );
        }
        out.push_str("</table>\n");
    }
    out.push_str("</body></html>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_escapes_names_from_the_database() {
        assert_eq!(
            escape("<b>\"x\"&'y'</b>"),
            "&lt;b&gt;&quot;x&quot;&amp;&#39;y&#39;&lt;/b&gt;"
        );
    }

    #[test]
    fn markdown_cells_stay_in_their_column() {
        assert_eq!(cell("a|b\nc"), "a\\|b c");
    }
}
