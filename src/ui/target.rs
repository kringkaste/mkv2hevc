//! Screen 3: target directory and naming scheme with live preview.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Cell, Clear, List, ListItem, Paragraph, Row, Table};

use super::widgets::{TextInput, centered, file_name, hints, selected_style};
use crate::app::{Action, App, Dialog, InputAction, Screen, expand_tilde};
use crate::fsbrowser::FileBrowser;
use crate::joblist;
use crate::naming::{self, Conflict, NamingInput, PlannedName, Titles};

impl App {
    pub fn target_key(&mut self, key: KeyEvent) {
        if self.target.picker.is_some() {
            self.picker_key(key);
            return;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let t = &mut self.target;
        match key.code {
            KeyCode::Esc => self.screen = Screen::Analyze,
            KeyCode::F(10) => self.request_start(),
            KeyCode::Char('g') if ctrl => self.request_start(),
            KeyCode::Char('p') if ctrl => {
                self.settings.return_to = Screen::Target;
                self.screen = Screen::Settings;
            }
            KeyCode::F(2) => t.toggle_movie(),
            KeyCode::Char('f') if ctrl => t.toggle_movie(),
            // File list in movie mode
            KeyCode::Up if t.focus == 5 && t.preview.selected().unwrap_or(0) > 0 => t.preview.select_previous(),
            KeyCode::Down if t.focus == 5 => {
                let next = t.preview.selected().map_or(0, |i| i + 1);
                t.preview.select(Some(next.min(self.job_files.len().saturating_sub(1))));
            }
            KeyCode::PageUp | KeyCode::PageDown if t.focus == 5 => {
                let cur = t.preview.selected().unwrap_or(0);
                let next = if key.code == KeyCode::PageUp { cur.saturating_sub(10) } else { cur + 10 };
                t.preview.select(Some(next.min(self.job_files.len().saturating_sub(1))));
            }
            KeyCode::Enter if t.focus == 5 => {
                if let Some(src) = t.preview.selected().and_then(|i| self.job_files.get(i)) {
                    self.dialog = Some(Dialog::Input {
                        title: tr!("target.title_for", file = file_name(src)),
                        input: TextInput::new(t.movie_title(src)),
                        action: InputAction::MovieTitle(src.clone()),
                    });
                }
            }
            KeyCode::Up | KeyCode::BackTab => t.move_focus(-1),
            KeyCode::Down | KeyCode::Tab => t.move_focus(1),
            KeyCode::PageUp => scroll(&mut t.preview, -10),
            KeyCode::PageDown => scroll(&mut t.preview, 10),
            KeyCode::Enter if t.focus == 0 => {
                let start = expand_tilde(t.fields[0].value.trim());
                let start = existing_ancestor(start).unwrap_or_else(|| self.browser.cwd.clone());
                t.picker = Some(FileBrowser::new(start, true));
            }
            KeyCode::Enter => t.move_focus(1),
            _ => {
                if let Some(field) = t.fields.get_mut(t.focus) {
                    field.handle(&key);
                }
            }
        }
    }

    fn picker_key(&mut self, key: KeyEvent) {
        let Some(p) = self.target.picker.as_mut() else { return };
        match key.code {
            KeyCode::Esc => self.target.picker = None,
            KeyCode::Up | KeyCode::Char('k') => p.move_by(-1),
            KeyCode::Down | KeyCode::Char('j') => p.move_by(1),
            KeyCode::PageUp => p.move_by(-15),
            KeyCode::PageDown => p.move_by(15),
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => {
                p.enter();
            }
            KeyCode::Left | KeyCode::Backspace | KeyCode::Char('h') => p.up(),
            KeyCode::Char('.') => {
                p.show_hidden = !p.show_hidden;
                p.reload();
            }
            KeyCode::Char(' ') => {
                let dir = match p.selected() {
                    Some(e) if e.name != ".." => e.path.clone(),
                    _ => p.cwd.clone(),
                };
                self.choose_target(dir);
            }
            KeyCode::Char('s') => {
                let dir = p.cwd.clone();
                self.choose_target(dir);
            }
            KeyCode::Char('c') => {
                let parent = p.cwd.clone();
                self.dialog = Some(Dialog::Input {
                    title: tr!("target.new_dir_in", dir = parent.display()),
                    input: TextInput::default(),
                    action: InputAction::CreateDir(parent),
                });
            }
            _ => {}
        }
    }

    fn choose_target(&mut self, dir: PathBuf) {
        self.target.fields[0].set(dir.display().to_string());
        self.target.picker = None;
        self.target.focus = 0;
        self.target.move_focus(1);
    }

    /// (season, episode) per file. In movie mode `{index}` simply counts up.
    fn naming_numbers(&self) -> Result<Vec<(u32, u32)>, String> {
        if self.target.movie {
            return Ok((1..=self.job_files.len() as u32).map(|i| (1, i)).collect());
        }
        let season = self.target.fields[2].value.trim().parse().map_err(|_| tr!("target.season_nan"))?;
        let start = self.target.fields[3].value.trim().parse().map_err(|_| tr!("target.episode_nan"))?;
        Ok(joblist::numbers(&self.job_entries, season, start))
    }

    fn target_dir(&self) -> Option<PathBuf> {
        let s = self.target.fields[0].value.trim();
        (!s.is_empty()).then(|| expand_tilde(s))
    }

    /// Validates the form and computes the target names.
    pub fn planned_names(&self) -> Result<(PathBuf, Vec<PlannedName>), String> {
        if !self.analysis_complete() {
            return Err(tr!("target.analysis_incomplete"));
        }
        let dir = self.target_dir().ok_or_else(|| tr!("target.missing_dir"))?;
        naming::check_target_dir(&self.target.fields[0].value)?;
        if !dir.is_absolute() {
            return Err(tr!("target.not_absolute"));
        }
        if dir.exists() && !dir.is_dir() {
            return Err(tr!("common.not_a_directory", path = dir.display()));
        }
        let numbers = self.naming_numbers()?;
        let planned = self.plan_names(&numbers, &dir);
        for (src, p) in self.job_files.iter().zip(&planned) {
            match &p.dest {
                Err(e) => return Err(format!("{}: {e}", file_name(src))),
                Ok(d) if p.conflict == Some(Conflict::Duplicate) => {
                    return Err(tr!("target.duplicate_name", name = naming::display_rel(d, &dir)));
                }
                Ok(d) if self.job_files.contains(d) => {
                    return Err(tr!("target.is_source", path = d.display()));
                }
                _ => {}
            }
        }
        Ok((dir, planned))
    }

    fn plan_names(&self, numbers: &[(u32, u32)], dir: &std::path::Path) -> Vec<PlannedName> {
        let movie_titles: Vec<String>;
        let titles = if self.target.movie {
            movie_titles = self.job_files.iter().map(|p| self.target.movie_title(p)).collect();
            Titles::Each(&movie_titles)
        } else {
            Titles::All(self.target.fields[1].value.trim())
        };
        let input = NamingInput {
            template: &self.target.fields[4].value,
            titles,
            windows_safe: self.cfg.naming.windows_safe,
        };
        naming::plan(&self.job_files, numbers, dir, &input)
    }

    fn request_start(&mut self) {
        let (dir, planned) = match self.planned_names() {
            Ok(x) => x,
            Err(e) => {
                self.message(&tr!("target.job_incomplete"), e);
                return;
            }
        };
        let exists = planned.iter().filter(|p| p.conflict == Some(Conflict::Exists)).count();
        let mut text = tr!("target.confirm", count = planned.len(), dir = dir.display());
        if !dir.exists() {
            text.push_str(&format!("\n{}", tr!("target.confirm_create")));
        }
        if exists > 0 {
            text.push_str(&format!("\n\n⚠ {}", tr!("target.confirm_exists", count = exists)));
        }
        text.push_str(&format!("\n\n{}", tr!("target.confirm_start")));
        self.confirm(&tr!("common.start"), text, Action::StartJob);
    }
}

fn scroll(state: &mut ratatui::widgets::TableState, delta: isize) {
    let cur = state.offset() as isize;
    *state.offset_mut() = (cur + delta).max(0) as usize;
}

fn existing_ancestor(mut p: PathBuf) -> Option<PathBuf> {
    if !p.is_absolute() {
        return None;
    }
    loop {
        if p.is_dir() {
            return Some(p);
        }
        if !p.pop() {
            return None;
        }
    }
}

pub fn draw(f: &mut Frame, area: Rect, app: &mut App) -> Line<'static> {
    let [form, preview] = Layout::vertical([Constraint::Length(9), Constraint::Min(4)]).areas(area);

    // Form
    let block = Block::bordered().border_type(BorderType::Rounded).title(if app.target.movie {
        format!(" {} ", tr!("target.title_movie"))
    } else {
        format!(" {} ", tr!("target.title_series"))
    });
    let inner = block.inner(form);
    f.render_widget(block, form);
    let rows = Layout::vertical([Constraint::Length(1); 7]).split(inner);
    let visible = app.target.focus_order().iter().copied().filter(|i| *i < 5);
    for (row, i) in visible.enumerate() {
        let label = crate::app::TargetForm::label(i);
        let [l, v] = Layout::horizontal([Constraint::Length(18), Constraint::Min(10)]).areas(rows[row]);
        let focused = app.target.focus == i && app.target.picker.is_none() && app.dialog.is_none();
        let style = if focused { Style::default().fg(Color::Yellow).bold() } else { Style::default() };
        f.render_widget(Paragraph::new(Span::styled(format!("{label}:"), style)), l);
        app.target.fields[i].render(f, v, focused);
    }
    f.render_widget(
        Paragraph::new(
            if app.target.movie {
                tr!("target.help_movie")
            } else {
                tr!("target.help_series")
            }
            .dark_gray(),
        ),
        rows[6],
    );

    // Preview
    let dir = app.target_dir().unwrap_or_default();
    let mut widths = vec![
        Constraint::Length(3),
        Constraint::Percentage(30),
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(15),
        Constraint::Length(30),
    ];
    let (rows, title) = match naming::check_target_dir(&app.target.fields[0].value).and_then(|()| app.naming_numbers()) {
        Err(e) => {
            // Error text across the full width
            widths = vec![Constraint::Length(3), Constraint::Fill(1)];
            let row = Row::new([Cell::from(""), Cell::from(Span::styled(e, Style::default().fg(Color::Red).bold()))]);
            (vec![row], format!(" {} ", tr!("target.preview")))
        }
        Ok(numbers) => {
            let planned = app.plan_names(&numbers, &dir);
            let conflicts = planned.iter().filter(|p| p.conflict.is_some()).count();
            let mut rows: Vec<Row> = Vec::new();
            let mut last_season = None;
            for (i, ((src, p), &(sn, _))) in app.job_files.iter().zip(&planned).zip(&numbers).enumerate() {
                if last_season != Some(sn) && numbers.first().map(|n| n.0) != numbers.last().map(|n| n.0) {
                    rows.push(Row::new(vec![
                        Cell::from(""),
                        Cell::from(Span::styled(format!("── {} ──", tr!("common.season", n = sn)), Style::default().fg(Color::Magenta).bold())),
                    ]));
                }
                last_season = Some(sn);
                rows.push({
                    let (dest, status) = match (&p.dest, &p.conflict) {
                        (Err(e), _) => (Span::styled(e.clone(), Style::default().fg(Color::Red)), Span::raw("")),
                        (Ok(d), None) => (Span::raw(naming::display_rel(d, &dir)), Span::styled(tr!("target.new"), Style::default().fg(Color::Green))),
                        (Ok(d), Some(Conflict::Exists)) => (
                            Span::styled(naming::display_rel(d, &dir), Style::default().fg(Color::Red)),
                            Span::styled(tr!("target.exists"), Style::default().fg(Color::Red)),
                        ),
                        (Ok(d), Some(Conflict::Duplicate)) => (
                            Span::styled(naming::display_rel(d, &dir), Style::default().fg(Color::Red).bold()),
                            Span::styled(tr!("target.duplicate"), Style::default().fg(Color::Red).bold()),
                        ),
                    };
                    let scan = app
                        .analysis
                        .get(src)
                        .and_then(|e| e.effective_scan())
                        .map(|s| Span::styled(s.to_string(), super::analyze::scan_style(s)))
                        .unwrap_or_default();
                    Row::new(vec![
                        Cell::from(format!("{}", i + 1)),
                        Cell::from(file_name(src)),
                        Cell::from("→"),
                        Cell::from(dest),
                        Cell::from(scan),
                        Cell::from(status),
                    ])
                });
            }
            let title = if conflicts > 0 {
                format!(" {} ", tr!("target.preview_conflicts", count = conflicts))
            } else {
                format!(" {} ", tr!("target.preview"))
            };
            (rows, title)
        }
    };
    let table = Table::new(rows, widths).row_highlight_style(selected_style()).block(Block::bordered().border_type(BorderType::Rounded).title(title));
    f.render_stateful_widget(table, preview, &mut app.target.preview);

    if let Some(p) = app.target.picker.as_mut() {
        let r = centered(area, area.width.saturating_sub(10).max(60), area.height.saturating_sub(4).max(10));
        f.render_widget(Clear, r);
        let items: Vec<ListItem> = p
            .entries
            .iter()
            .map(|e| ListItem::new(Span::styled(format!("{}/", e.name), Style::default().fg(Color::Blue).bold())))
            .collect();
        let list = List::new(items)
            .block(
                Block::bordered()
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(Color::Yellow))
                    .title(format!(" {} ", tr!("target.picker_title", dir = p.cwd.display()))),
            )
            .highlight_style(selected_style())
            .highlight_symbol("▌");
        f.render_stateful_widget(list, r, &mut p.state);
        return hints(&[
            ("←→", &tr!("target.hint_navigate")),
            ("Space", &tr!("target.hint_pick_selected")),
            ("s", &tr!("target.hint_pick_current")),
            ("c", &tr!("target.hint_new_dir")),
            ("Esc", &tr!("common.cancel")),
        ]);
    }

    if app.target.focus == 5 {
        return hints(&[
            ("↑↓", &tr!("target.hint_movie")),
            ("Enter", &tr!("target.hint_edit_title")),
            ("Tab", &tr!("target.hint_field")),
            ("F2", &tr!("target.hint_series_mode")),
            ("Ctrl+P", &tr!("common.profiles")),
            ("Esc", &tr!("common.back")),
            ("F10/Ctrl+G", &tr!("common.start")),
        ]);
    }
    hints(&[
        ("↑↓/Tab", &tr!("target.hint_field")),
        ("F2", &if app.target.movie { tr!("target.hint_series_mode") } else { tr!("target.hint_movie_mode") }),
        ("Enter", &tr!("target.hint_choose_dir")),
        ("PgUp/Dn", &tr!("target.preview")),
        ("Ctrl+P", &tr!("common.profiles")),
        ("Esc", &tr!("common.back")),
        ("F10/Ctrl+G", &tr!("common.start")),
    ])
}
