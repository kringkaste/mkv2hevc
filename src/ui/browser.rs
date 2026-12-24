//! Screen 1: browse the file system and add MKVs to the job in order.

use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, List, ListItem, Paragraph, Wrap};

use super::widgets::{TextInput, file_name, hints, selected_style};
use crate::app::{App, Dialog, Focus, InputAction, ProbeState, Screen};
use crate::joblist::{self, JobEntry};
use crate::probe::fmt_duration;

impl App {
    pub fn browser_key(&mut self, key: KeyEvent) {
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        match key.code {
            KeyCode::Char('q') => self.request_quit(),
            KeyCode::Tab | KeyCode::BackTab => {
                self.focus = match self.focus {
                    Focus::Files => Focus::Job,
                    Focus::Job => Focus::Files,
                };
                if self.focus == Focus::Job && self.job_state.selected().is_none() && !self.job_entries.is_empty() {
                    self.job_state.select(Some(0));
                }
            }
            KeyCode::Char('n') => self.goto_analyze(),
            KeyCode::Char('s') => self.insert_season_break(),
            KeyCode::Char('p') => {
                self.settings.return_to = Screen::Browser;
                self.screen = Screen::Settings;
            }
            _ => match self.focus {
                Focus::Files => self.files_key(key),
                Focus::Job => self.joblist_key(key, shift),
            },
        }
        self.want_probe_for_selection();
    }

    fn files_key(&mut self, key: KeyEvent) {
        let b = &mut self.browser;
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => b.move_by(-1),
            KeyCode::Down | KeyCode::Char('j') => b.move_by(1),
            KeyCode::PageUp => b.move_by(-15),
            KeyCode::PageDown => b.move_by(15),
            KeyCode::Home => b.move_by(isize::MIN / 2),
            KeyCode::End => b.select_last(),
            KeyCode::Left | KeyCode::Backspace | KeyCode::Char('h') => b.up(),
            KeyCode::Right | KeyCode::Char('l') => {
                b.enter();
            }
            KeyCode::Enter => {
                if !b.enter() {
                    self.add_selected();
                }
            }
            KeyCode::Char(' ') => {
                self.add_selected();
                self.browser.move_by(1);
            }
            KeyCode::Char('a') => {
                let files = self.browser.mkv_files();
                let before = self.job_files.len();
                for f in files {
                    if !self.job_files.contains(&f) {
                        self.job_entries.push(JobEntry::File(f.clone()));
                        self.job_files.push(f);
                    }
                }
                let n = self.job_files.len() - before;
                self.set_status(tr!("browser.added", count = n));
            }
            KeyCode::Char('.') => {
                b.show_hidden = !b.show_hidden;
                b.reload();
            }
            KeyCode::Char('f') => {
                b.show_all = !b.show_all;
                b.reload();
            }
            KeyCode::Char('r') => b.reload(),
            KeyCode::Char('g') => {
                self.dialog = Some(Dialog::Input {
                    title: tr!("browser.goto"),
                    input: TextInput::new(self.browser.cwd.display().to_string()),
                    action: InputAction::GoTo,
                });
            }
            _ => {}
        }
    }

    fn add_selected(&mut self) {
        let Some(e) = self.browser.selected() else { return };
        if !e.is_mkv {
            return;
        }
        let p = e.path.clone();
        if self.job_files.contains(&p) {
            self.set_status(tr!("browser.already_added", file = file_name(&p)));
        } else {
            self.job_entries.push(JobEntry::File(p));
            self.sync_job_files();
        }
    }

    /// Inserts a season break: after the selected entry in the job list,
    /// otherwise at the end.
    fn insert_season_break(&mut self) {
        if self.job_entries.is_empty() {
            self.set_status(tr!("browser.break_needs_files"));
            return;
        }
        let pos = match (self.focus, self.job_state.selected()) {
            (Focus::Job, Some(i)) => (i + 1).min(self.job_entries.len()),
            _ => self.job_entries.len(),
        };
        self.job_entries.insert(pos, JobEntry::SeasonBreak);
        if self.focus == Focus::Job {
            self.job_state.select(Some(pos));
        }
        let season = joblist::season_after_break(&self.job_entries, pos, self.start_season());
        self.set_status(tr!("browser.break_added", season = season));
    }

    fn joblist_key(&mut self, key: KeyEvent, shift: bool) {
        let len = self.job_entries.len();
        if len == 0 {
            return;
        }
        let cur = self.job_state.selected().unwrap_or(0).min(len - 1);
        match key.code {
            KeyCode::Up if shift => self.move_job(cur, -1),
            KeyCode::Down if shift => self.move_job(cur, 1),
            KeyCode::Char('K') => self.move_job(cur, -1),
            KeyCode::Char('J') => self.move_job(cur, 1),
            KeyCode::Up | KeyCode::Char('k') => self.job_state.select(Some(cur.saturating_sub(1))),
            KeyCode::Down | KeyCode::Char('j') => self.job_state.select(Some((cur + 1).min(len - 1))),
            KeyCode::Home => self.job_state.select(Some(0)),
            KeyCode::End => self.job_state.select(Some(len - 1)),
            KeyCode::Char('d') | KeyCode::Delete | KeyCode::Backspace => {
                self.job_entries.remove(cur);
                self.sync_job_files();
                let len = self.job_entries.len();
                self.job_state.select((len > 0).then(|| cur.min(len - 1)));
            }
            KeyCode::Char('D') => {
                self.job_entries.clear();
                self.sync_job_files();
                self.job_state.select(None);
            }
            _ => {}
        }
    }

    fn move_job(&mut self, cur: usize, delta: isize) {
        let new = cur as isize + delta;
        if new < 0 || new as usize >= self.job_entries.len() {
            return;
        }
        self.job_entries.swap(cur, new as usize);
        self.sync_job_files();
        self.job_state.select(Some(new as usize));
    }

    fn goto_analyze(&mut self) {
        if self.job_files.is_empty() {
            self.set_status(tr!("browser.job_empty"));
            return;
        }
        // Drop analysis results of removed files
        let files = self.job_files.clone();
        self.analysis.retain(|p, _| files.contains(p));
        self.start_analysis();
        self.analyze_state.select(Some(0));
        self.screen = Screen::Analyze;
    }
}

fn panel(title: String, focused: bool) -> Block<'static> {
    let b = Block::bordered().border_type(BorderType::Rounded).title(title);
    if focused {
        b.border_style(Style::default().fg(Color::Cyan))
    } else {
        b.border_style(Style::default().fg(Color::DarkGray))
    }
}

pub fn draw(f: &mut Frame, area: Rect, app: &mut App) -> Line<'static> {
    let [left, right] = Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)]).areas(area);
    let [joblist, info] = Layout::vertical([Constraint::Min(5), Constraint::Length(11)]).areas(right);

    // Files
    let b = &mut app.browser;
    let items: Vec<ListItem> = b
        .entries
        .iter()
        .map(|e| {
            let pos = app.job_files.iter().position(|p| *p == e.path);
            let mark = match pos {
                Some(i) => Span::styled(format!("{:>3} ", i + 1), Style::default().fg(Color::Green).bold()),
                None => Span::raw("    "),
            };
            let name = if e.is_dir {
                Span::styled(format!("{}/", e.name), Style::default().fg(Color::Blue).bold())
            } else if e.is_mkv {
                Span::raw(e.name.clone())
            } else {
                Span::styled(e.name.clone(), Style::default().fg(Color::DarkGray))
            };
            ListItem::new(Line::from(vec![mark, name]))
        })
        .collect();
    let mut title = format!(" {} ", b.cwd.display());
    if let Some(err) = &b.error {
        title = format!(" {} – {err} ", b.cwd.display());
    }
    let list = List::new(items)
        .block(panel(title, app.focus == Focus::Files))
        .highlight_style(selected_style())
        .highlight_symbol("▌");
    f.render_stateful_widget(list, left, &mut b.state);

    // Job (files with season/episode, breaks on their own line)
    let start_season = app.start_season();
    let start_index: u32 = app.target.fields[3].value.trim().parse().unwrap_or(1);
    let numbers = joblist::numbers(&app.job_entries, start_season, start_index);
    let mut file_no = 0;
    let mut season = start_season;
    let items: Vec<ListItem> = app
        .job_entries
        .iter()
        .map(|e| match e {
            JobEntry::File(p) => {
                let (s, i) = numbers[file_no];
                file_no += 1;
                ListItem::new(Line::from(vec![
                    Span::styled(
                        if app.target.movie { format!("{file_no:2} ") } else { format!("S{s:02}E{i:02} ") },
                        Style::default().fg(Color::Green),
                    ),
                    Span::raw(file_name(p)),
                    Span::styled(
                        format!("  {}", p.parent().map(|d| d.display().to_string()).unwrap_or_default()),
                        Style::default().fg(Color::DarkGray),
                    ),
                ]))
            }
            JobEntry::SeasonBreak => {
                season += 1;
                ListItem::new(Line::from(Span::styled(
                    format!("──────── {} ────────", tr!("common.season", n = season)),
                    Style::default().fg(Color::Magenta).bold(),
                )))
            }
        })
        .collect();
    let breaks = app.job_entries.len() - app.job_files.len();
    let title = if breaks > 0 {
        format!(" {} ", tr!("browser.title_job_seasons", files = app.job_files.len(), seasons = breaks + 1))
    } else {
        format!(" {} ", tr!("browser.title_job", files = app.job_files.len()))
    };
    let list = List::new(items)
        .block(panel(title, app.focus == Focus::Job))
        .highlight_style(selected_style())
        .highlight_symbol("▌");
    f.render_stateful_widget(list, joblist, &mut app.job_state);

    // Info about the selected file
    let path: Option<PathBuf> = match app.focus {
        Focus::Files => app.browser.selected().filter(|e| e.is_mkv).map(|e| e.path.clone()),
        Focus::Job => app.job_state.selected().and_then(|i| app.job_entries.get(i)).and_then(|e| e.path().cloned()),
    };
    let lines = info_lines(app, path.as_deref());
    f.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: false }).block(panel(format!(" {} ", tr!("browser.title_info")), false)),
        info,
    );

    match app.focus {
        Focus::Files => hints(&[
            ("←→", &tr!("browser.hint_dir")),
            ("Space", &tr!("browser.hint_add")),
            ("a", &tr!("browser.hint_all")),
            ("s", &tr!("browser.hint_break")),
            ("g", &tr!("browser.hint_goto")),
            ("f", &tr!("browser.hint_all_files")),
            ("Tab", &tr!("browser.hint_job")),
            ("p", &tr!("common.profiles")),
            ("n", &tr!("common.next")),
            ("q", &tr!("common.quit")),
        ]),
        Focus::Job => hints(&[
            ("K/J ⇧↑↓", &tr!("browser.hint_move")),
            ("d", &tr!("browser.hint_remove")),
            ("s", &tr!("browser.hint_break_after")),
            ("D", &tr!("browser.hint_clear")),
            ("Tab", &tr!("browser.hint_files")),
            ("n", &tr!("common.next")),
            ("q", &tr!("common.quit")),
        ]),
    }
}

fn info_lines(app: &App, path: Option<&Path>) -> Vec<Line<'static>> {
    let Some(path) = path else {
        return vec![Line::from(tr!("info.none").dark_gray())];
    };
    let mut lines = vec![Line::from(file_name(path).bold())];
    match app.probes.get(path) {
        None | Some(ProbeState::Loading) => lines.push(Line::from(tr!("info.loading").dark_gray())),
        Some(ProbeState::Failed(e)) => lines.push(Line::from(Span::styled(e.clone(), Style::default().fg(Color::Red)))),
        Some(ProbeState::Ready(i)) => {
            if let Some(v) = &i.video {
                lines.push(Line::from(format!(
                    "{:<12}{} {}x{} {} fps  DAR {}",
                    tr!("info.video"),
                    v.codec,
                    v.width,
                    v.height,
                    v.fps().map(|f| format!("{f:.3}")).unwrap_or_else(|| v.frame_rate.clone()),
                    v.dar.as_deref().unwrap_or("?")
                )));
                lines.push(Line::from(format!(
                    "{:<12}{}",
                    tr!("info.field_order"),
                    v.field_order.clone().unwrap_or_else(|| tr!("info.unknown"))
                )));
            }
            lines.push(Line::from(format!(
                "{:<12}{}   {}",
                tr!("info.duration"),
                i.duration.map(fmt_duration).unwrap_or_else(|| "?".into()),
                tr!("info.chapters", count = i.chapters)
            )));
            let audio: Vec<String> = i.audio.iter().map(|s| s.short()).collect();
            lines.push(Line::from(format!("{:<12}{}", tr!("info.audio"), if audio.is_empty() { "–".into() } else { audio.join(", ") })));
            let subs: Vec<String> = i.subtitles.iter().map(|s| s.short()).collect();
            lines.push(Line::from(format!("{:<12}{}", tr!("info.subtitles"), if subs.is_empty() { "–".into() } else { subs.join(", ") })));
            if let Ok(m) = std::fs::metadata(path) {
                lines.push(Line::from(format!("{:<12}{}", tr!("info.size"), fmt_size(m.len()))));
            }
        }
    }
    lines
}

pub fn fmt_size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.2} GB", b / 1e9)
    } else {
        format!("{:.1} MB", b / 1e6)
    }
}
