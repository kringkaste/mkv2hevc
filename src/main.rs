rust_i18n::i18n!("locales", fallback = "en");

/// Translated text as `String`. The keys live in `locales/*.toml`.
macro_rules! tr {
    ($($args:tt)*) => {
        rust_i18n::t!($($args)*).into_owned()
    };
}

mod app;
mod config;
mod encode;
mod fsbrowser;
mod i18n;
mod job;
mod joblist;
mod naming;
mod notify;
mod probe;
mod runner;
mod scan;
mod ui;

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use crossterm::event::{Event, EventStream};
use futures::StreamExt;
use ratatui::DefaultTerminal;
use tokio::sync::mpsc;

use app::{App, AppEvent, Dirs};
use config::Config;

/// Checks whether a tool can be run.
fn check_tool(cmd: &str) -> Result<()> {
    let ok = std::process::Command::new(cmd)
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok {
        bail!("{}", tr!("cli.tool_missing", cmd = cmd));
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    // System language first, so errors before the config is loaded are translated too
    i18n::init(i18n::Language::Auto);
    let mut start_dir: Option<PathBuf> = None;
    let mut test_notify = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{}", tr!("cli.usage"));
                return Ok(());
            }
            "-V" | "--version" => {
                println!("mkv2hevc {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--test-notify" => test_notify = true,
            a if a.starts_with('-') => bail!("{}\n\n{}", tr!("cli.unknown_option", arg = a), tr!("cli.usage")),
            a => start_dir = Some(PathBuf::from(a)),
        }
    }

    let dirs = Dirs::new()?;
    let cfg = Config::load_or_create(&dirs.config)?;
    i18n::init(cfg.language);
    if test_notify {
        return run_test_notify(&cfg, &dirs).await;
    }
    check_tool(&cfg.tools.ffprobe)?;
    check_tool(&cfg.tools.ffmpeg)?;

    let start_dir = start_dir
        .or_else(|| cfg.paths.source.clone())
        .map(Ok)
        .unwrap_or_else(std::env::current_dir)?;
    let start_dir = std::fs::canonicalize(&start_dir)
        .with_context(|| tr!("cli.start_dir_missing", dir = start_dir.display()))?;

    let (tx, rx) = mpsc::unbounded_channel();
    let mut app = App::new(cfg, dirs, start_dir, tx);

    let mut terminal = ratatui::init();
    let result = run(&mut terminal, &mut app, rx).await;
    ratatui::restore();
    result
}

/// Sends one sample notification each for "file failed" and "job finished".
async fn run_test_notify(cfg: &Config, dirs: &Dirs) -> Result<()> {
    use job::{ItemStatus, Job, JobItem};
    use notify::Notification;

    if cfg.notify.command.trim().is_empty() {
        bail!("{}", tr!("cli.no_command", path = dirs.config.display()));
    }
    let item = |n: u32, status, message: Option<&str>| JobItem {
        src: format!("/source/title_t{n:02}.mkv").into(),
        dest: format!("/target/Season 01/Test Series - S01E{n:02}.mkv").into(),
        scan: scan::ScanType::Progressive,
        duration: Some(2700.0),
        status,
        message: message.map(String::from),
        log: Some(dirs.logs.join(format!("test/{n:03}-title_t{n:02}.log"))),
    };
    let job = Job::new(
        "/target".into(),
        cfg.profiles.clone(),
        cfg.tools.ffmpeg.clone(),
        vec![
            item(1, ItemStatus::Done, None),
            item(2, ItemStatus::Failed, Some(&format!("ffmpeg exit status: 1: {}", tr!("cli.test_message")))),
            item(3, ItemStatus::Done, None),
        ],
    );
    println!("{}\n", tr!("cli.command", cmd = cfg.notify.command.trim()));
    let tests = [
        Notification::item_failed(&job, 1),
        Notification::finished(&job, Duration::from_secs(2 * 3600 + 14 * 60 + 5)),
    ];
    let mut failed = false;
    for n in tests {
        println!("[{}] {}", n.event, n.title);
        match notify::send(&cfg.notify, &n).await {
            Ok(_) => println!("  -> {}", tr!("cli.sent")),
            Err(e) => {
                failed = true;
                println!("  -> {}", tr!("cli.error", error = e));
            }
        }
    }
    if failed {
        bail!("{}", tr!("cli.notify_failed"));
    }
    Ok(())
}

async fn run(terminal: &mut DefaultTerminal, app: &mut App, mut rx: mpsc::UnboundedReceiver<AppEvent>) -> Result<()> {
    let mut events = EventStream::new();
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    loop {
        terminal.draw(|f| ui::draw(f, app))?;
        if app.should_quit {
            return Ok(());
        }
        tokio::select! {
            ev = events.next() => match ev {
                Some(Ok(Event::Key(key))) => app.on_key(key),
                Some(Ok(_)) => {}
                Some(Err(e)) => return Err(e.into()),
                None => return Ok(()),
            },
            Some(ev) = rx.recv() => {
                app.on_app_event(ev);
                // Batch progress events instead of redrawing for every line
                while let Ok(ev) = rx.try_recv() {
                    app.on_app_event(ev);
                }
            }
            _ = tick.tick() => app.on_tick(),
        }
    }
}
