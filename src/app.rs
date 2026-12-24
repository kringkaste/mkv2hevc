//! Central app state, background events and dialogs.
//! Per-screen key handling and drawing live in `ui::*`.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::widgets::{ListState, TableState};
use tokio::sync::mpsc::UnboundedSender;

use crate::config::Config;
use crate::encode::Progress;
use crate::fsbrowser::FileBrowser;
use crate::job::{self, ItemStatus, Job};
use crate::joblist::{self, JobEntry};
use crate::probe::{self, ProbeInfo};
use crate::runner::{self, RunnerCmd, RunnerEvent};
use crate::scan::{self, Detection, ScanType};
use crate::ui::widgets::TextInput;

pub enum AppEvent {
    Probe(PathBuf, Result<ProbeInfo, String>),
    AnalysisStarted(PathBuf),
    Analysis(PathBuf, Result<(ProbeInfo, Detection), String>),
    Runner(RunnerEvent),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Browser,
    Analyze,
    Target,
    Settings,
    Run,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Files,
    Job,
}

pub enum ProbeState {
    Loading,
    Ready(ProbeInfo),
    Failed(String),
}

pub enum AnalysisState {
    Queued,
    Running,
    Done(Box<ProbeInfo>, Detection),
    Failed(String),
}

pub struct AnalysisEntry {
    pub state: AnalysisState,
    pub override_scan: Option<ScanType>,
}

impl AnalysisEntry {
    pub fn effective_scan(&self) -> Option<ScanType> {
        self.override_scan.or(match &self.state {
            AnalysisState::Done(_, d) => Some(d.detected),
            _ => None,
        })
    }
}

#[derive(Debug, Clone)]
pub enum Action {
    Quit,
    AbortRunAndQuit,
    StartJob,
    AbortRun,
    SkipCurrent,
}

#[derive(Debug, Clone)]
pub enum InputAction {
    CreateDir(PathBuf),
    GoTo,
    MovieTitle(PathBuf),
    EditSetting { profile: usize, field: usize },
}

pub enum Dialog {
    Confirm { title: String, text: String, action: Action },
    Input { title: String, input: TextInput, action: InputAction },
    Message { title: String, text: String },
    Resume { path: PathBuf, job: Box<Job> },
}

pub struct Dirs {
    pub config: PathBuf,
    pub jobs: PathBuf,
    pub logs: PathBuf,
}

impl Dirs {
    pub fn new() -> Result<Self> {
        let pd = directories::ProjectDirs::from("", "", "mkv2hevc")
            .ok_or_else(|| anyhow::anyhow!("{}", tr!("cli.no_home")))?;
        let state = pd.state_dir().unwrap_or(pd.data_local_dir()).to_path_buf();
        Ok(Self {
            config: pd.config_dir().join("config.toml"),
            jobs: state.join("jobs"),
            logs: state.join("logs"),
        })
    }
}

pub struct TargetForm {
    /// 0 directory, 1 title, 2 season, 3 first episode, 4 template,
    /// 5 file list (movie mode only)
    pub focus: usize,
    pub fields: [TextInput; 5],
    pub picker: Option<FileBrowser>,
    pub preview: TableState,
    /// Movie mode: one title per file instead of season/episode.
    pub movie: bool,
    /// Template of the inactive mode.
    pub other_template: TextInput,
    /// Movie titles set by hand; otherwise `naming::suggest_title` applies.
    pub movie_titles: HashMap<PathBuf, String>,
}

impl TargetForm {
    /// Label of a form field, see `focus`.
    pub fn label(field: usize) -> String {
        match field {
            0 => tr!("target.label_dir"),
            1 => tr!("target.label_title"),
            2 => tr!("target.label_season"),
            3 => tr!("target.label_episode"),
            _ => tr!("target.label_template"),
        }
    }

    pub fn toggle_movie(&mut self) {
        self.movie = !self.movie;
        std::mem::swap(&mut self.fields[4], &mut self.other_template);
        self.preview = TableState::default();
        self.focus = if self.fields[0].value.trim().is_empty() {
            0
        } else if self.movie {
            5
        } else {
            1
        };
        self.sync_selection();
    }

    /// Field order in the current mode.
    pub fn focus_order(&self) -> &'static [usize] {
        if self.movie { &[0, 4, 5] } else { &[0, 1, 2, 3, 4] }
    }

    pub fn move_focus(&mut self, delta: isize) {
        let order = self.focus_order();
        let pos = order.iter().position(|f| *f == self.focus).unwrap_or(0) as isize;
        self.focus = order[(pos + delta).rem_euclid(order.len() as isize) as usize];
        self.sync_selection();
    }

    /// Show the selection in the file list only while it has the focus.
    fn sync_selection(&mut self) {
        let sel = (self.focus == 5).then(|| self.preview.selected().unwrap_or(0));
        self.preview.select(sel);
    }

    pub fn movie_title(&self, src: &std::path::Path) -> String {
        self.movie_titles.get(src).cloned().unwrap_or_else(|| crate::naming::suggest_title(src))
    }
}

pub struct SettingsView {
    pub row: usize,
    pub col: usize,
    pub return_to: Screen,
    pub dirty: bool,
}

pub struct RunView {
    pub job: Job,
    pub cmd: UnboundedSender<RunnerCmd>,
    pub current: Option<usize>,
    pub progress: Option<Progress>,
    pub cmdline: String,
    pub log_path: Option<PathBuf>,
    pub log: VecDeque<String>,
    pub started: Instant,
    pub item_started: Instant,
    pub finished: Option<bool>,
    /// Total runtime, set once the run has finished.
    pub runtime: Option<Duration>,
    pub table: TableState,
}

pub struct App {
    pub cfg: Config,
    pub dirs: Dirs,
    pub tx: UnboundedSender<AppEvent>,
    analysis_tx: UnboundedSender<PathBuf>,
    pub screen: Screen,
    pub dialog: Option<Dialog>,
    pub status: Option<(String, Instant)>,
    pub should_quit: bool,
    quit_after_abort: bool,

    // Selection
    pub browser: FileBrowser,
    pub focus: Focus,
    /// Job including season breaks (source of truth, `job_state` indexes into it).
    pub job_entries: Vec<JobEntry>,
    /// Only the files from `job_entries` (derived, see `sync_job_files`).
    pub job_files: Vec<PathBuf>,
    pub job_state: ListState,
    pub probes: HashMap<PathBuf, ProbeState>,
    probe_wanted: Option<(PathBuf, Instant)>,

    // Analysis
    pub analysis: HashMap<PathBuf, AnalysisEntry>,
    pub analyze_state: TableState,

    pub target: TargetForm,
    pub settings: SettingsView,
    pub run: Option<RunView>,
}

impl App {
    pub fn new(cfg: Config, dirs: Dirs, start_dir: PathBuf, tx: UnboundedSender<AppEvent>) -> Self {
        let analysis_tx = spawn_analysis_worker(cfg.clone(), tx.clone());
        let target_dir = cfg
            .paths
            .target
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let template = cfg.naming.template.clone();
        let movie_template = cfg.naming.movie_template.clone();
        let mut app = Self {
            browser: FileBrowser::new(start_dir, false),
            cfg,
            dirs,
            tx,
            analysis_tx,
            screen: Screen::Browser,
            dialog: None,
            status: None,
            should_quit: false,
            quit_after_abort: false,
            focus: Focus::Files,
            job_entries: Vec::new(),
            job_files: Vec::new(),
            job_state: ListState::default(),
            probes: HashMap::new(),
            probe_wanted: None,
            analysis: HashMap::new(),
            analyze_state: TableState::default(),
            target: TargetForm {
                focus: 0,
                fields: [
                    TextInput::new(target_dir),
                    TextInput::default(),
                    TextInput::new("1"),
                    TextInput::new("1"),
                    TextInput::new(template),
                ],
                picker: None,
                preview: TableState::default(),
                movie: false,
                other_template: TextInput::new(movie_template),
                movie_titles: HashMap::new(),
            },
            settings: SettingsView { row: 0, col: 0, return_to: Screen::Browser, dirty: false },
            run: None,
        };
        if let Some((path, job)) = job::find_incomplete(&app.dirs.jobs).into_iter().next() {
            app.dialog = Some(Dialog::Resume { path, job: Box::new(job) });
        }
        app.want_probe_for_selection();
        app
    }

    /// Call after every change to `job_entries`.
    pub fn sync_job_files(&mut self) {
        self.job_files = joblist::files(&self.job_entries);
    }

    /// First season from the target form (fallback 1).
    pub fn start_season(&self) -> u32 {
        self.target.fields[2].value.trim().parse().unwrap_or(1)
    }

    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into(), Instant::now()));
    }

    pub fn message(&mut self, title: &str, text: impl Into<String>) {
        self.dialog = Some(Dialog::Message { title: title.into(), text: text.into() });
    }

    pub fn confirm(&mut self, title: &str, text: impl Into<String>, action: Action) {
        self.dialog = Some(Dialog::Confirm { title: title.into(), text: text.into(), action });
    }

    pub fn is_running(&self) -> bool {
        self.run.as_ref().is_some_and(|r| r.finished.is_none())
    }

    // ---------- Probe (info panel) ----------

    /// Queues the selected file; it is probed once the selection rests for a moment.
    pub fn want_probe_for_selection(&mut self) {
        let path = match self.focus {
            Focus::Files => self.browser.selected().filter(|e| e.is_mkv).map(|e| e.path.clone()),
            Focus::Job => self
                .job_state
                .selected()
                .and_then(|i| self.job_entries.get(i))
                .and_then(|e| e.path().cloned()),
        };
        self.probe_wanted = path
            .filter(|p| !self.probes.contains_key(p))
            .map(|p| (p, Instant::now()));
    }

    fn spawn_probe(&mut self, path: PathBuf) {
        self.probes.insert(path.clone(), ProbeState::Loading);
        let tx = self.tx.clone();
        let ffprobe = self.cfg.tools.ffprobe.clone();
        tokio::spawn(async move {
            let r = probe::probe(&ffprobe, &path).await.map_err(|e| format!("{e:#}"));
            let _ = tx.send(AppEvent::Probe(path, r));
        });
    }

    pub fn on_tick(&mut self) {
        if let Some((p, t)) = &self.probe_wanted
            && t.elapsed() > Duration::from_millis(150)
        {
            let p = p.clone();
            self.probe_wanted = None;
            if !self.probes.contains_key(&p) {
                self.spawn_probe(p);
            }
        }
        if self.status.as_ref().is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(5)) {
            self.status = None;
        }
    }

    // ---------- Analysis ----------

    /// Starts the analysis for all job files without a result.
    pub fn start_analysis(&mut self) {
        let todo: Vec<PathBuf> = self
            .job_files
            .iter()
            .filter(|p| match self.analysis.get(*p) {
                None => true,
                Some(e) => matches!(e.state, AnalysisState::Failed(_)),
            })
            .cloned()
            .collect();
        for p in todo {
            self.queue_analysis(p);
        }
    }

    pub fn queue_analysis(&mut self, p: PathBuf) {
        let override_scan = self.analysis.get(&p).and_then(|e| e.override_scan);
        self.analysis.insert(p.clone(), AnalysisEntry { state: AnalysisState::Queued, override_scan });
        let _ = self.analysis_tx.send(p);
    }

    pub fn analysis_complete(&self) -> bool {
        self.job_files.iter().all(|p| {
            self.analysis.get(p).is_some_and(|e| {
                matches!(e.state, AnalysisState::Done(..)) || e.override_scan.is_some()
            })
        })
    }

    // ---------- Events from background tasks ----------

    pub fn on_app_event(&mut self, ev: AppEvent) {
        match ev {
            AppEvent::Probe(p, r) => {
                let st = match r {
                    Ok(i) => ProbeState::Ready(i),
                    Err(e) => ProbeState::Failed(e),
                };
                self.probes.insert(p, st);
            }
            AppEvent::AnalysisStarted(p) => {
                if let Some(e) = self.analysis.get_mut(&p) {
                    e.state = AnalysisState::Running;
                }
            }
            AppEvent::Analysis(p, r) => {
                let state = match r {
                    Ok((info, det)) => {
                        self.probes.insert(p.clone(), ProbeState::Ready(info.clone()));
                        AnalysisState::Done(Box::new(info), det)
                    }
                    Err(e) => AnalysisState::Failed(e),
                };
                let e = self
                    .analysis
                    .entry(p)
                    .or_insert(AnalysisEntry { state: AnalysisState::Queued, override_scan: None });
                e.state = state;
            }
            AppEvent::Runner(ev) => self.on_runner_event(ev),
        }
    }

    fn on_runner_event(&mut self, ev: RunnerEvent) {
        let Some(run) = self.run.as_mut() else { return };
        match ev {
            RunnerEvent::Started { idx, cmdline, log } => {
                run.current = Some(idx);
                run.progress = None;
                run.cmdline = cmdline;
                run.log_path = Some(log);
                run.item_started = Instant::now();
                run.job.items[idx].status = ItemStatus::Running;
                run.job.items[idx].message = None;
                run.table.select(Some(idx));
            }
            RunnerEvent::Progress { idx, progress } => {
                if run.current == Some(idx) {
                    run.progress = Some(progress);
                }
            }
            RunnerEvent::Log { line } => {
                run.log.push_back(line);
                while run.log.len() > 200 {
                    run.log.pop_front();
                }
            }
            RunnerEvent::ItemDone { idx, status, message } => {
                if status == ItemStatus::Failed && self.cfg.notify.bell {
                    ring_bell();
                }
                run.job.items[idx].status = status;
                run.job.items[idx].message = message;
                run.current = None;
                run.progress = None;
            }
            RunnerEvent::Finished { aborted } => {
                run.finished = Some(aborted);
                run.runtime = Some(run.started.elapsed());
                run.current = None;
                if !aborted && self.cfg.notify.bell {
                    ring_bell();
                }
                if self.quit_after_abort {
                    self.should_quit = true;
                }
            }
        }
    }

    // ---------- Keys ----------

    pub fn on_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        if self.dialog.is_some() {
            self.on_dialog_key(key);
            return;
        }
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.request_quit();
            return;
        }
        match self.screen {
            Screen::Browser => self.browser_key(key),
            Screen::Analyze => self.analyze_key(key),
            Screen::Target => self.target_key(key),
            Screen::Settings => self.settings_key(key),
            Screen::Run => self.run_key(key),
        }
    }

    pub fn request_quit(&mut self) {
        if self.is_running() {
            self.confirm(
                &tr!("dialog.quit"),
                tr!("dialog.quit_running"),
                Action::AbortRunAndQuit,
            );
        } else if !self.job_files.is_empty() && self.run.is_none() {
            self.confirm(&tr!("dialog.quit"), tr!("dialog.quit_unstarted"), Action::Quit);
        } else {
            self.should_quit = true;
        }
    }

    fn on_dialog_key(&mut self, key: KeyEvent) {
        let Some(dialog) = self.dialog.take() else { return };
        match dialog {
            Dialog::Message { .. } => {
                if !matches!(key.code, KeyCode::Enter | KeyCode::Esc | KeyCode::Char(' ') | KeyCode::Char('q')) {
                    self.dialog = Some(dialog);
                }
            }
            Dialog::Confirm { title, text, action } => match key.code {
                KeyCode::Char('j' | 'J' | 'y' | 'Y') | KeyCode::Enter => self.do_action(action),
                KeyCode::Char('n' | 'N') | KeyCode::Esc => {}
                _ => self.dialog = Some(Dialog::Confirm { title, text, action }),
            },
            Dialog::Input { title, mut input, action } => match key.code {
                KeyCode::Enter => self.do_input(action, input.value),
                KeyCode::Esc => {}
                _ => {
                    input.handle(&key);
                    self.dialog = Some(Dialog::Input { title, input, action });
                }
            },
            Dialog::Resume { path, job } => match key.code {
                KeyCode::Char('j' | 'J' | 'y' | 'Y') | KeyCode::Enter => self.start_runner(*job),
                KeyCode::Char('n' | 'N') | KeyCode::Esc => {}
                KeyCode::Char('d' | 'D' | 'v' | 'V') => {
                    let mut job = *job;
                    for i in &mut job.items {
                        if matches!(i.status, ItemStatus::Pending | ItemStatus::Running) {
                            i.status = ItemStatus::Skipped;
                            i.message = Some(tr!("message.discarded"));
                        }
                    }
                    match job.save(&self.dirs.jobs) {
                        Ok(()) => self.set_status(tr!("dialog.job_discarded", id = job.id)),
                        Err(e) => self.message(&tr!("common.error"), format!("{e:#}")),
                    }
                }
                _ => self.dialog = Some(Dialog::Resume { path, job }),
            },
        }
    }

    fn do_action(&mut self, action: Action) {
        match action {
            Action::Quit => self.should_quit = true,
            Action::AbortRunAndQuit => {
                self.quit_after_abort = true;
                if let Some(r) = &self.run {
                    let _ = r.cmd.send(RunnerCmd::Abort);
                }
                if !self.is_running() {
                    self.should_quit = true;
                }
            }
            Action::AbortRun => {
                if let Some(r) = &self.run {
                    let _ = r.cmd.send(RunnerCmd::Abort);
                }
            }
            Action::SkipCurrent => {
                if let Some(r) = &self.run {
                    let _ = r.cmd.send(RunnerCmd::Skip);
                }
            }
            Action::StartJob => self.start_job(),
        }
    }

    fn do_input(&mut self, action: InputAction, value: String) {
        match action {
            InputAction::CreateDir(parent) => {
                let name = value.trim();
                if name.is_empty() || name.contains('/') {
                    self.message(&tr!("common.error"), tr!("dialog.bad_dir_name"));
                    return;
                }
                if let Err(e) = crate::naming::check_target_dir(name) {
                    self.message(&tr!("common.error"), e);
                    return;
                }
                let dir = parent.join(name);
                match std::fs::create_dir_all(&dir) {
                    Ok(()) => {
                        if let Some(p) = self.target.picker.as_mut() {
                            p.cd(dir);
                        }
                    }
                    Err(e) => self.message(&tr!("common.error"), format!("{}: {e}", dir.display())),
                }
            }
            InputAction::MovieTitle(src) => {
                let t = value.trim();
                // empty: back to the suggestion
                if t.is_empty() {
                    self.target.movie_titles.remove(&src);
                } else {
                    self.target.movie_titles.insert(src, t.to_string());
                }
                let next = self.target.preview.selected().map_or(0, |i| i + 1);
                self.target.preview.select(Some(next.min(self.job_files.len().saturating_sub(1))));
            }
            InputAction::GoTo => {
                let p = expand_tilde(value.trim());
                if p.is_dir() {
                    self.browser.cd(p);
                    self.want_probe_for_selection();
                } else {
                    self.message(&tr!("common.error"), tr!("common.not_a_directory", path = p.display()));
                }
            }
            InputAction::EditSetting { profile, field } => {
                if let Err(e) = crate::ui::settings::apply_edit(&mut self.cfg.profiles, profile, field, &value) {
                    self.message(&tr!("dialog.bad_value"), e);
                } else {
                    self.settings.dirty = true;
                }
            }
        }
    }

    // ---------- Start job ----------

    pub fn start_job(&mut self) {
        let (dir, planned) = match self.planned_names() {
            Ok(x) => x,
            Err(e) => {
                self.message(&tr!("target.job_incomplete"), e);
                return;
            }
        };
        let mut items = Vec::new();
        for (src, pn) in self.job_files.iter().zip(planned) {
            let entry = &self.analysis[src];
            let duration = match &entry.state {
                AnalysisState::Done(info, _) => info.duration,
                _ => None,
            };
            items.push(job::JobItem {
                src: src.clone(),
                dest: pn.dest.expect("checked"),
                scan: entry.effective_scan().expect("checked"),
                duration,
                status: ItemStatus::Pending,
                message: None,
                log: None,
            });
        }
        let job = Job::new(dir, self.cfg.profiles.clone(), self.cfg.tools.ffmpeg.clone(), items);
        if let Err(e) = job.save(&self.dirs.jobs) {
            self.message(&tr!("common.error"), tr!("dialog.job_not_saved", error = format!("{e:#}")));
            return;
        }
        self.start_runner(job);
    }

    pub fn start_runner(&mut self, job: Job) {
        let tx = self.tx.clone();
        let emit: runner::Emit = Arc::new(move |ev| {
            let _ = tx.send(AppEvent::Runner(ev));
        });
        let mut shown = job.clone();
        shown.reset_running();
        let cmd = runner::spawn(job, self.dirs.jobs.clone(), self.dirs.logs.clone(), self.cfg.notify.clone(), emit);
        self.run = Some(RunView {
            job: shown,
            cmd,
            current: None,
            progress: None,
            cmdline: String::new(),
            log_path: None,
            log: VecDeque::new(),
            started: Instant::now(),
            item_started: Instant::now(),
            finished: None,
            runtime: None,
            table: TableState::default().with_selected(0),
        });
        self.screen = Screen::Run;
    }

    /// Back to the selection with an empty job after a run.
    pub fn reset_after_run(&mut self) {
        self.run = None;
        self.job_entries.clear();
        self.job_files.clear();
        self.job_state.select(None);
        self.analysis.clear();
        self.target.movie_titles.clear();
        self.target.preview = TableState::default();
        self.browser.reload();
        self.screen = Screen::Browser;
    }
}

/// Terminal bell (BEL): tmux flags the window, many terminals report it.
fn ring_bell() {
    use std::io::Write;
    let mut out = std::io::stdout();
    let _ = out.write_all(b"\x07");
    let _ = out.flush();
}

pub fn expand_tilde(s: &str) -> PathBuf {
    if let Some(rest) = s.strip_prefix('~')
        && let Some(home) = directories::BaseDirs::new()
    {
        return home.home_dir().join(rest.trim_start_matches('/'));
    }
    PathBuf::from(s)
}

/// A single worker analyzes sequentially (idet is heavy on IO and CPU).
fn spawn_analysis_worker(cfg: Config, tx: UnboundedSender<AppEvent>) -> UnboundedSender<PathBuf> {
    let (atx, mut arx) = tokio::sync::mpsc::unbounded_channel::<PathBuf>();
    tokio::spawn(async move {
        while let Some(path) = arx.recv().await {
            let _ = tx.send(AppEvent::AnalysisStarted(path.clone()));
            let r = async {
                let info = probe::probe(&cfg.tools.ffprobe, &path).await?;
                let det = scan::detect(&cfg.tools.ffmpeg, &path, &info, &cfg.analysis).await;
                anyhow::Ok((info, det))
            }
            .await
            .map_err(|e| format!("{e:#}"));
            let _ = tx.send(AppEvent::Analysis(path, r));
        }
    });
    atx
}
