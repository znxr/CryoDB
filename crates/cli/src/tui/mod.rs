mod app;
mod keys;
mod render;
mod splash;
mod state;

use std::{
    io,
    time::{Duration, Instant},
};

use crossterm::{
    event::{self, DisableBracketedPaste, EnableBracketedPaste, Event as TermEvent, KeyEventKind},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{Terminal, backend::CrosstermBackend};
use storage::Storage;

use crate::{args::TargetArgs, error::CliError, output::Printer};

const FRAME: Duration = Duration::from_millis(80);
const SPLASH: Duration = Duration::from_millis(1200);

fn restore() {
    let _ = disable_raw_mode();
    let _ = execute!(
        io::stdout(),
        DisableBracketedPaste,
        LeaveAlternateScreen,
        crossterm::cursor::Show
    );
}

pub fn run(target: &TargetArgs, storage: Storage, printer: &Printer) -> Result<(), CliError> {
    use std::io::IsTerminal;
    if !io::stdout().is_terminal() || !io::stdin().is_terminal() {
        return Err(
            CliError::usage("The terminal interface needs an interactive terminal.")
                .with_hint("Use `cryo query` or `cryo shell` in scripts."),
        );
    }
    let mut app = state::App::new(storage, printer.max_rows);
    if target.connection.is_some() || target.url.is_some() || target.file.is_some() {
        app.connect(target.clone());
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore();
        previous(info);
    }));
    enable_raw_mode().map_err(|error| {
        CliError::general(format!("Could not start the terminal interface: {error}"))
    })?;
    if let Err(error) = execute!(io::stdout(), EnterAlternateScreen, EnableBracketedPaste) {
        restore();
        return Err(CliError::general(error.to_string()));
    }
    let result = run_loop(&mut app);
    restore();
    if let Some(client) = app.client.take() {
        runtime::block_on(client.close());
    }
    result
}

fn run_loop(app: &mut state::App) -> Result<(), CliError> {
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))
        .map_err(|error| CliError::general(error.to_string()))?;
    show_splash(&mut terminal)?;
    let mut last = Instant::now();
    while !app.quit {
        while let Ok(event) = app.rx.try_recv() {
            app.handle(event);
        }
        terminal
            .draw(|frame| render::draw(frame, app))
            .map_err(|error| CliError::general(error.to_string()))?;
        if event::poll(FRAME).map_err(|error| CliError::general(error.to_string()))? {
            match event::read().map_err(|error| CliError::general(error.to_string()))? {
                TermEvent::Key(key) if key.kind != KeyEventKind::Release => keys::handle(app, key),
                TermEvent::Paste(text) => keys::paste(app, text),
                _ => {}
            }
        }
        if last.elapsed() >= FRAME {
            app.tick = app.tick.wrapping_add(1);
            last = Instant::now();
        }
    }
    Ok(())
}

fn show_splash(terminal: &mut Terminal<CrosstermBackend<io::Stdout>>) -> Result<(), CliError> {
    let failed = |error: io::Error| CliError::general(error.to_string());
    let size = terminal.size().map_err(failed)?;
    let Some(art) = splash::art_for(size.width, size.height) else {
        return Ok(());
    };
    terminal
        .draw(|frame| splash::draw(frame, &art))
        .map_err(failed)?;
    let until = Instant::now() + SPLASH;
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        if event::poll(left).map_err(failed)?
            && let TermEvent::Key(key) = event::read().map_err(failed)?
            && key.kind != KeyEventKind::Release
        {
            break;
        }
    }
    Ok(())
}
