mod config;
mod demo;
mod homeassistant;
mod state;
mod ui;

use anyhow::Result;
use clap::Parser;
use crossterm::{
    cursor::Show,
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::mpsc;

use crate::state::FetchCommand;

#[derive(Parser, Debug)]
#[command(name = "emon")]
#[command(about = "Terminal UI for real-time energy monitoring from Home Assistant")]
#[command(
    version = env!("CARGO_PKG_VERSION"),
    disable_version_flag = true,
    disable_help_flag = true
)]
#[command(
    after_help = "EMON - Terminal UI for real-time energy monitoring from Home Assistant\n\nEMON"
)]
struct Args {
    #[arg(short, long, help = "Path to custom config file")]
    config: Option<PathBuf>,

    #[arg(
        long,
        conflicts_with = "config",
        help = "Show synthetic data; no Home Assistant, config file or token needed"
    )]
    demo: bool,

    #[arg(short = 'h', long, action = clap::ArgAction::Help, help = "Print help information")]
    help: (),

    #[arg(short = 'v', long, action = clap::ArgAction::Version, help = "Print version information")]
    version: (),
}

/// Raw mode + alternate screen for as long as it lives. Dropping it restores
/// the terminal on every exit path: normal quit, an `?` error, or a signal
/// (R1). Panics on the UI thread are covered by the panic hook.
struct TerminalGuard;

impl TerminalGuard {
    fn enter() -> Result<Self> {
        enable_raw_mode()?;
        // From here on, Drop undoes whatever succeeded.
        let guard = TerminalGuard;
        execute!(io::stdout(), EnterAlternateScreen)?;
        Ok(guard)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen, Show);
    }
}

/// Set `flag` when SIGTERM, SIGHUP or SIGINT arrives, so the UI loop exits
/// through its normal path and the terminal is restored (R2).
fn watch_signals(flag: Arc<AtomicBool>) -> Result<()> {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate())?;
    let mut hup = signal(SignalKind::hangup())?;
    let mut int = signal(SignalKind::interrupt())?;
    tokio::spawn(async move {
        tokio::select! {
            _ = term.recv() => {}
            _ = hup.recv() => {}
            _ = int.recv() => {}
        }
        flag.store(true, Ordering::SeqCst);
    });
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();

    // Demo mode never reads or creates a config file.
    let config = if args.demo {
        config::demo_config()
    } else {
        let config = match config::load_config_at(args.config.as_deref())? {
            config::Loaded::Config(config) => *config,
            config::Loaded::CreatedDefault(path) => {
                // First run: not an error (C4).
                println!(
                    "Created {}.\nSet home_assistant.url and token, map your sensor entity ids, then run emon again.\nOr try `emon --demo` first.",
                    path.display()
                );
                return Ok(());
            }
        };
        // Validate config before touching the terminal so failures print to
        // stderr and exit non-zero without corrupting the user's terminal.
        // The error names the actual file, including a -c path (C5).
        let path = config::config_path(args.config.as_deref())?;
        config
            .validate()
            .map_err(|e| anyhow::anyhow!("{e} (in {})", path.display()))?;
        config
    };
    let config_path = args.config.clone();

    // Install a panic hook (before entering raw mode) that restores the terminal
    // if a panic occurs anywhere, then delegates to the previous hook.
    // Only a panic on the UI (main) thread tears the screen down. A panic in
    // a background task must not leave the UI drawing over a restored
    // terminal (R4): it is reported in the UI through spawn_fetch_loop.
    let original_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic_info| {
        if std::thread::current().name() == Some("main") {
            let _ = disable_raw_mode();
            let _ = execute!(io::stdout(), LeaveAlternateScreen, Show);
            original_hook(panic_info);
        }
    }));

    let quit_signal = Arc::new(AtomicBool::new(false));
    watch_signals(quit_signal.clone())?;

    let _terminal_guard = TerminalGuard::enter()?;
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;

    let task_config = config.clone();
    let mut app = state::AppState::new(config, config_path);

    // Background fetch task: the UI loop never awaits the network, so input
    // stays responsive even with Home Assistant down mid-timeout. Commands
    // (pause/refresh) flow to the task over an unbounded channel (keypresses
    // must never block or be dropped); results flow back over a small bounded
    // channel drained non-blockingly every frame. The task fetches once
    // immediately at startup — the UI shows "connecting..." meanwhile — then
    // at the configured interval, backing off exponentially on failures.
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (result_tx, mut result_rx) = mpsc::channel(8);
    let mut fetch_stopped = if args.demo {
        let source = Arc::new(demo::DemoSource::new(task_config.clone()));
        state::spawn_fetch_loop(source, task_config, cmd_rx, result_tx)
    } else {
        let source = Arc::new(homeassistant::HomeAssistant::new(
            task_config.home_assistant.url.clone(),
            task_config.home_assistant.token.clone(),
        ));
        state::spawn_fetch_loop(source, task_config, cmd_rx, result_tx)
    };

    // UI refresh rate for counter updates (100ms for smooth counting).
    let ui_refresh_rate = Duration::from_millis(100);

    // Previous-iteration clocks for the sleep/wake guard below.
    let mut prev_wall = SystemTime::now();
    let mut prev_mono = Instant::now();

    loop {
        // Sleep/wake guard: all timestamps are Instants, which pause during
        // macOS sleep. After a nap the chart would splice yesterday's curve
        // seamlessly onto now and the staleness indicator would claim "LIVE".
        // Compare elapsed wall clock vs elapsed monotonic time per iteration;
        // on divergence, drop history and staleness anchors.
        let now_wall = SystemTime::now();
        let now_mono = Instant::now();
        let monotonic_elapsed = now_mono.duration_since(prev_mono);
        let wall_elapsed = now_wall.duration_since(prev_wall).map_err(|e| e.duration());
        if state::clock_jump_detected(monotonic_elapsed, wall_elapsed) {
            app.handle_clock_jump();
            let _ = cmd_tx.send(FetchCommand::ClockJump);
        }
        prev_wall = now_wall;
        prev_mono = now_mono;

        // Apply every fetch result that arrived since the last frame. try_recv
        // never blocks; an empty (or closed) channel just means nothing new.
        while let Ok(result) = result_rx.try_recv() {
            app.apply(result);
        }
        if !app.fetch_stopped {
            if let Ok(message) = fetch_stopped.try_recv() {
                app.fetch_task_stopped(message);
            }
        }
        if quit_signal.load(Ordering::SeqCst) {
            break;
        }

        terminal.draw(|f| ui::render(f, &app))?;

        // Pace the loop on the UI frame budget; fetch scheduling lives
        // entirely in the background task.
        if event::poll(ui_refresh_rate)? {
            if let Event::Key(key) = event::read()? {
                // Only react to key presses. On platforms that also emit
                // Release/Repeat events (e.g. Windows) every key would
                // otherwise fire its binding twice.
                if key.kind != KeyEventKind::Press {
                    continue;
                }

                // While the help overlay is open it is modal: the first key press
                // only closes it and is fully consumed (it does not also quit,
                // pause, refresh, etc.). This includes ?, Esc, q and Ctrl+C.
                if app.show_help {
                    app.show_help = false;
                    continue;
                }

                let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

                // Quit keys always act, even while the error popup is up.
                match key.code {
                    KeyCode::Char('q') | KeyCode::Esc => break,
                    KeyCode::Char('c') if ctrl => break,
                    _ => {}
                }

                // An unacknowledged error popup swallows the (non-quit) key
                // that dismisses it, so dismissal can't also toggle state
                // underneath — e.g. space silently pausing polling. The error
                // itself stays set (the header keeps showing the failure
                // state); only a successful fetch clears it.
                if app.error.is_some() && !app.error_acknowledged {
                    app.error_acknowledged = true;
                    continue;
                }

                match key.code {
                    // Pause/resume the periodic fetch loop.
                    KeyCode::Char(' ') | KeyCode::Char('p') => {
                        app.paused = !app.paused;
                        // send only fails when the task is gone, in which
                        // case there is nothing left to pause.
                        let _ = cmd_tx.send(FetchCommand::SetPaused(app.paused));
                    }
                    // Force an immediate one-off fetch, even while paused.
                    KeyCode::Char('r') => {
                        let _ = cmd_tx.send(FetchCommand::Refresh);
                    }
                    // Open the keybinding help overlay.
                    KeyCode::Char('?') => app.show_help = true,
                    _ => {}
                }
            }
        }
    }

    // Closing the command channel stops the fetch task; runtime shutdown on
    // return aborts any request still in flight.
    drop(cmd_tx);

    // _terminal_guard restores the terminal when it drops here.
    Ok(())
}
