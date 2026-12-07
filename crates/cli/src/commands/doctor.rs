use storage::Storage;

use crate::{
    error::CliError,
    launch::app_binary,
    output::{Grid, Printer, text},
    target::saved_connections,
};

fn row(grid: &mut Grid, check: &str, ok: bool, detail: impl Into<String>) {
    grid.push(vec![
        text(check),
        text(if ok { "ok" } else { "warn" }),
        text(detail.into()),
    ]);
}

fn on_path() -> Option<std::path::PathBuf> {
    let name = if cfg!(windows) { "cryo.exe" } else { "cryo" };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
}

pub fn run(storage: &Storage, printer: &Printer) -> Result<(), CliError> {
    let mut grid = Grid::new(&["check", "status", "detail"]);
    row(&mut grid, "version", true, env!("CARGO_PKG_VERSION"));
    let exe = std::env::current_exe()
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    row(&mut grid, "binary", true, exe);
    match on_path() {
        Some(path) => row(
            &mut grid,
            "command",
            true,
            format!("cryo on PATH: {}", path.display()),
        ),
        None => row(
            &mut grid,
            "command",
            false,
            "cryo is not on PATH; install the command from Cryo's settings",
        ),
    }
    match app_binary() {
        Some(path) => row(&mut grid, "app", true, path.display().to_string()),
        None => row(
            &mut grid,
            "app",
            false,
            "the Cryo app was not found next to this command",
        ),
    }
    let dir = storage.dir();
    let probe = dir.join(".cryo-doctor");
    let writable = std::fs::write(&probe, b"").and_then(|()| std::fs::remove_file(&probe));
    row(
        &mut grid,
        "config",
        writable.is_ok(),
        match writable {
            Ok(()) => dir.display().to_string(),
            Err(error) => format!("{}: {error}", dir.display()),
        },
    );
    match saved_connections(storage) {
        Ok(connections) => row(
            &mut grid,
            "connections",
            true,
            format!("{} saved", connections.len()),
        ),
        Err(error) => row(&mut grid, "connections", false, error.message),
    }
    match storage.keyring_unavailable_reason() {
        None => row(&mut grid, "keyring", true, "system keyring available"),
        Some(reason) => row(&mut grid, "keyring", false, reason),
    }
    for (tool, names) in [
        ("pg_dump", &["pg_dump"][..]),
        ("mysqldump", &["mariadb-dump", "mysqldump"][..]),
    ] {
        match db::tools::find_program(names) {
            Some(path) => row(&mut grid, tool, true, path.display().to_string()),
            None => row(
                &mut grid,
                tool,
                false,
                "not installed (only the Backup tab needs it)",
            ),
        }
    }
    printer.grid(&grid)
}
