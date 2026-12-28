mod app;
mod event;
mod format;
mod layout;
mod theme;
mod widgets;

use anyhow::Result;
use crossterm::{
    event::{self as ct_event, DisableMouseCapture, EnableMouseCapture, Event},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{Terminal, backend::CrosstermBackend, layout::Rect};
use std::io;

pub use app::App;

use crate::{aggregate::AggregateSnapshot, cli::TuiSnapshots, domain::SessionKey};

pub fn run<F>(snapshot: AggregateSnapshot, reload: F) -> Result<()>
where
    F: FnMut() -> Result<AggregateSnapshot>,
{
    run_with_initial(snapshot, None, reload)
}

pub fn run_with_initial<F>(
    snapshot: AggregateSnapshot,
    initial: Option<SessionKey>,
    mut reload: F,
) -> Result<()>
where
    F: FnMut() -> Result<AggregateSnapshot>,
{
    let empty_claude = crate::aggregate::aggregate(vec![])?;
    run_with_snapshots(
        TuiSnapshots {
            main: snapshot,
            claude: empty_claude.clone(),
        },
        initial,
        false,
        move || {
            Ok(TuiSnapshots {
                main: reload()?,
                claude: empty_claude.clone(),
            })
        },
    )
}

pub fn run_with_snapshots<F>(
    snapshots: TuiSnapshots,
    initial: Option<SessionKey>,
    start_in_claude: bool,
    mut reload: F,
) -> Result<()>
where
    F: FnMut() -> Result<TuiSnapshots>,
{
    let _guard = TerminalGuard::enter()?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let mut app = App::with_snapshots(snapshots.main, snapshots.claude, initial, start_in_claude);
    let mut last_area = Rect::default();

    loop {
        terminal.draw(|frame| {
            last_area = frame.area();
            widgets::render(frame, &mut app);
        })?;
        // Mouse capture also sends every pointer movement. Wait for an
        // actionable event before drawing the next frame.
        loop {
            match ct_event::read()? {
                Event::Key(key) => {
                    if event::handle_key_snapshots(&mut app, key, &mut reload)? {
                        return Ok(());
                    }
                    break;
                }
                Event::Mouse(mouse) if event::handle_mouse(&mut app, mouse, last_area) => break,
                Event::Resize(..) => break,
                _ => {}
            }
        }
    }
}

pub struct TerminalGuard;

impl TerminalGuard {
    pub fn enter() -> Result<Self> {
        enable_raw_mode()?;
        execute!(io::stdout(), EnterAlternateScreen, EnableMouseCapture)?;
        Ok(Self)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableMouseCapture);
    }
}
