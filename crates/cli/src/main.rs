mod args;
mod commands;
mod config;
mod error;
mod guide;
mod launch;
mod output;
mod target;
mod tui;
mod url_text;

use clap::{CommandFactory, Parser};

use serde_json::json;
use storage::Storage;

use crate::{
    args::{Cli, Command},
    commands::query::Script,
    error::CliError,
    output::Printer,
};

fn main() {
    if let Some(code) = db::tunnel::askpass_main() {
        std::process::exit(code);
    }
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            let code = if error.use_stderr() {
                error::Kind::Usage.code()
            } else {
                0
            };
            let _ = error.print();
            std::process::exit(code);
        }
    };
    let mut cli = cli;
    let config = storage::config_dir()
        .map(|dir| config::CliConfig::load(&dir))
        .unwrap_or_default();
    if let Err(error) = config::apply(&config, &mut cli.target, &mut cli.output) {
        Printer::new(&cli.output).error(&error);
        std::process::exit(error.kind.code());
    }
    let printer = Printer::new(&cli.output);
    let code = match run(cli, &printer) {
        Ok(()) => 0,
        Err(error) => {
            if !error.is_shown() {
                printer.error(&error);
            }
            error.kind.code()
        }
    };
    std::process::exit(code);
}

fn open_storage() -> Result<Storage, CliError> {
    Storage::open().map_err(|error| {
        CliError::general(format!("Cryo could not open its settings folder: {error}"))
    })
}

fn run(cli: Cli, printer: &Printer) -> Result<(), CliError> {
    let Some(command) = cli.command else {
        if std::env::args_os().len() > 1 {
            return Err(CliError::usage("Nothing to do.").with_hint("Run `cryo --help`."));
        }
        return launch::open(None);
    };
    match command {
        Command::Version => {
            let version = env!("CARGO_PKG_VERSION");
            if printer.is_json() {
                printer.ok(json!({ "version": version }))
            } else {
                printer.line(&format!("cryo {version}"))
            }
        }
        Command::Guide => {
            if printer.is_json() {
                printer.ok(json!({ "guide": guide::GUIDE }))
            } else {
                printer.line(guide::GUIDE.trim_end())
            }
        }
        Command::Completion(args) => {
            let mut command = Cli::command();
            clap_complete::generate(args.shell, &mut command, "cryo", &mut std::io::stdout());
            Ok(())
        }
        Command::Open(args) => {
            let id = match args.name {
                Some(name) => {
                    let storage = open_storage()?;
                    let connections = target::saved_connections(&storage)?;
                    Some(target::find_connection(&connections, &name)?.id)
                }
                None => None,
            };
            launch::open(id)
        }
        Command::Connections(args) => {
            let storage = open_storage()?;
            commands::connections::run(args.action.as_ref(), &storage, printer, &cli.target)
        }
        Command::History(args) => {
            let storage = open_storage()?;
            commands::history::run(&args, &cli.target, &storage, printer)
        }
        Command::Mcp => commands::mcp::serve(),
        Command::Shell => {
            let storage = open_storage()?;
            commands::shell::run(&cli.target, &storage, printer)
        }
        Command::Tui => {
            let storage = open_storage()?;
            tui::run(&cli.target, storage, printer)
        }
        Command::Doctor => {
            let storage = open_storage()?;
            commands::doctor::run(&storage, printer)
        }
        Command::Lint(args) => commands::sqlfiles::lint(printer, &args.files),
        Command::Format(args) => {
            commands::sqlfiles::format(printer, &args.files, args.write, args.lowercase)
        }
        Command::Ping => {
            let storage = open_storage()?;
            commands::connections::ping(&cli.target, &storage, printer)
        }
        command => {
            let storage = open_storage()?;
            let target = target::resolve(&cli.target, &storage)?;
            match command {
                Command::Query(args) => {
                    let sql = commands::query::read_sql(&args.sql, args.input.as_deref())?;
                    commands::query::run(
                        &target,
                        printer,
                        Script {
                            sql,
                            transaction: args.transaction,
                            continue_on_error: args.continue_on_error,
                        },
                    )
                }
                Command::Run(args) => {
                    let sql = commands::query::read_sql(&[], Some(&args.script))?;
                    commands::query::run(
                        &target,
                        printer,
                        Script {
                            sql,
                            transaction: args.transaction,
                            continue_on_error: args.continue_on_error,
                        },
                    )
                }
                Command::Explain(args) => {
                    let sql = commands::query::read_sql(&args.sql, None)?;
                    commands::query::explain(&target, printer, &sql)
                }
                Command::Databases | Command::Db { .. } => {
                    commands::catalog::databases(&target, printer)
                }
                Command::Schemas => commands::catalog::schemas(&target, printer),
                Command::Tables(args) => commands::catalog::tables(&target, printer, &args),
                Command::Describe(args) => commands::catalog::describe(&target, printer, &args),
                Command::Context(args) => commands::context::run(&target, printer, &args),
                Command::Ask(args) => commands::ask::run(&target, &storage, printer, &args),
                Command::Views(args) => {
                    commands::catalog::views(&target, printer, args.schema.as_deref())
                }
                Command::Indexes(args) => {
                    commands::catalog::indexes(&target, printer, args.table.as_deref())
                }
                Command::Relations => commands::catalog::foreign_keys(&target, printer),
                Command::Constraints(args) => {
                    commands::catalog::constraints(&target, printer, args.table.as_deref())
                }
                Command::Size => commands::server::size(&target, printer),
                Command::Search(args) => commands::server::search(&target, printer, &args.needle),
                Command::Value(args) => {
                    let sql = commands::query::read_sql(&args.sql, None)?;
                    commands::server::value(&target, printer, &sql)
                }
                Command::ServerInfo => commands::server::server_info(&target, printer),
                Command::Health => commands::server::health(&target, printer),
                Command::Schema(args) => {
                    commands::docs::render(&target, printer, args.kind, args.table.as_deref(), None)
                }
                Command::Docs(args) => commands::docs::render(
                    &target,
                    printer,
                    args.kind,
                    args.table.as_deref(),
                    args.out.as_deref(),
                ),
                Command::Dump(args) => commands::dump::dump(
                    &target,
                    printer,
                    commands::dump::DumpOptions {
                        schema: !args.data_only,
                        data: !args.schema_only,
                        table: args.table.as_deref(),
                        out: args.out.as_deref(),
                    },
                ),
                Command::Restore(args) => {
                    let sql = commands::query::read_sql(&[], args.script.as_deref())?;
                    commands::dump::restore(
                        &target,
                        printer,
                        &sql,
                        commands::dump::RestoreOptions {
                            transaction: args.transaction,
                            continue_on_error: args.continue_on_error,
                            dry_run: args.dry_run,
                        },
                    )
                }
                Command::Validate(args) => {
                    commands::sqlfiles::validate(&target, printer, &args.files)
                }
                _ => unreachable!("handled above"),
            }
        }
    }
}
