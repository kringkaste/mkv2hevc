//! View and edit the profiles (progressive / interlaced / telecined).

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Cell, Paragraph, Row, Table, TableState, Wrap};

use super::widgets::{TextInput, hints};
use crate::app::{App, Dialog, InputAction};
use crate::config::{Profile, Profiles};
use crate::encode::{build_args, shell_line};
use crate::scan::{FieldOrder, ScanType};

pub const FIELDS: [&str; 6] = ["Codec", "CRF", "Preset", "x265-params", "Video filter", "Extra args"];

fn field_name(field: usize) -> String {
    match field {
        4 => tr!("settings.video_filter"),
        5 => tr!("settings.extra_args"),
        _ => FIELDS[field].into(),
    }
}

pub fn field_value(p: &Profile, field: usize) -> String {
    match field {
        0 => p.video_codec.clone(),
        1 => p.crf.to_string(),
        2 => p.preset.clone(),
        3 => p.x265_params.clone(),
        4 => p.video_filter.clone(),
        _ => p.extra_args.join(" "),
    }
}

pub fn apply_edit(profiles: &mut Profiles, profile: usize, field: usize, value: &str) -> Result<(), String> {
    let p = profiles.by_index_mut(profile);
    let v = value.trim();
    match field {
        0 => {
            if v.is_empty() {
                return Err(tr!("settings.codec_empty"));
            }
            p.video_codec = v.into();
        }
        1 => {
            let crf: f32 = v.replace(',', ".").parse().map_err(|_| tr!("settings.not_a_number", value = v))?;
            if !(0.0..=51.0).contains(&crf) {
                return Err(tr!("settings.crf_range"));
            }
            p.crf = crf;
        }
        2 => p.preset = v.into(),
        3 => p.x265_params = v.into(),
        4 => p.video_filter = v.into(),
        _ => p.extra_args = v.split_whitespace().map(String::from).collect(),
    }
    Ok(())
}

impl App {
    pub fn settings_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let s = &mut self.settings;
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => self.screen = self.settings.return_to,
            KeyCode::Char('s') if ctrl => self.save_config(),
            KeyCode::Up | KeyCode::Char('k') => s.row = s.row.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => s.row = (s.row + 1).min(FIELDS.len() - 1),
            KeyCode::Left | KeyCode::Char('h') | KeyCode::BackTab => s.col = s.col.saturating_sub(1),
            KeyCode::Right | KeyCode::Char('l') | KeyCode::Tab => s.col = (s.col + 1).min(2),
            KeyCode::Enter | KeyCode::Char('e') => {
                let (profile, field) = (s.col, s.row);
                let value = field_value(self.cfg.profiles.by_index(profile), field);
                self.dialog = Some(Dialog::Input {
                    title: format!("{} – {}", Profiles::name(profile), field_name(field)),
                    input: TextInput::new(value),
                    action: InputAction::EditSetting { profile, field },
                });
            }
            KeyCode::Char('a') => {
                // Apply the selected value to all profiles
                let v = field_value(self.cfg.profiles.by_index(s.col), s.row);
                for i in 0..3 {
                    let _ = apply_edit(&mut self.cfg.profiles, i, s.row, &v);
                }
                s.dirty = true;
                self.set_status(tr!("settings.applied_to_all", field = field_name(self.settings.row)));
            }
            _ => {}
        }
    }

    fn save_config(&mut self) {
        match self.cfg.save(&self.dirs.config) {
            Ok(()) => {
                self.settings.dirty = false;
                self.set_status(tr!("settings.saved", path = self.dirs.config.display()));
            }
            Err(e) => self.message(&tr!("common.error"), format!("{e:#}")),
        }
    }
}

pub fn draw(f: &mut Frame, area: Rect, app: &mut App) -> Line<'static> {
    let [table_area, cmd_area] = Layout::vertical([Constraint::Length(FIELDS.len() as u16 + 4), Constraint::Min(4)]).areas(area);
    let s = &app.settings;
    let header = Row::new(
        std::iter::once(Cell::from(""))
            .chain((0..3).map(|i| {
                let st = if i == s.col { Style::default().fg(Color::Yellow).bold().underlined() } else { Style::default().fg(Color::Yellow) };
                Cell::from(Span::styled(Profiles::name(i), st))
            }))
            .collect::<Vec<_>>(),
    );
    let rows: Vec<Row> = (0..FIELDS.len())
        .map(|fi| {
            let mut cells = vec![Cell::from(Span::styled(field_name(fi), Style::default().bold()))];
            for pi in 0..3 {
                let v = field_value(app.cfg.profiles.by_index(pi), fi);
                let v = if v.is_empty() { "–".to_string() } else { v };
                let style = if fi == s.row && pi == s.col {
                    super::widgets::selected_style()
                } else if pi > 0 && field_value(app.cfg.profiles.by_index(pi), fi) == field_value(&app.cfg.profiles.progressive, fi) {
                    Style::default().fg(Color::DarkGray)
                } else {
                    Style::default()
                };
                cells.push(Cell::from(Span::styled(v, style)));
            }
            Row::new(cells)
        })
        .collect();
    let title = if s.dirty {
        format!(" {} ", tr!("settings.title_dirty", path = app.dirs.config.display()))
    } else {
        format!(" {} ", tr!("settings.title", path = app.dirs.config.display()))
    };
    let table = Table::new(
        rows,
        [Constraint::Length(13), Constraint::Fill(1), Constraint::Fill(1), Constraint::Fill(1)],
    )
    .header(header)
    .column_spacing(2)
    .block(Block::bordered().border_type(BorderType::Rounded).title(title));
    f.render_stateful_widget(table, table_area, &mut TableState::default());

    // Sample command for the selected profile
    let scan = match s.col {
        0 => ScanType::Progressive,
        1 => ScanType::Interlaced(FieldOrder::Tff),
        _ => ScanType::Telecined,
    };
    let args = build_args(
        app.cfg.profiles.by_index(s.col),
        scan,
        std::path::Path::new(&tr!("settings.example_source")),
        std::path::Path::new(&tr!("settings.example_target")),
    );
    let text = vec![
        Line::from(shell_line(&app.cfg.tools.ffmpeg, &args)),
        Line::from(""),
        Line::from(
            tr!("settings.help").dark_gray(),
        ),
    ];
    f.render_widget(
        Paragraph::new(text)
            .wrap(Wrap { trim: false })
            .block(Block::bordered().border_type(BorderType::Rounded).title(format!(" {} ", tr!("settings.command_title", scan = scan)))),
        cmd_area,
    );

    hints(&[
        ("←↑↓→", &tr!("settings.hint_cell")),
        ("Enter", &tr!("settings.hint_edit")),
        ("a", &tr!("settings.hint_all")),
        ("Ctrl+S", &tr!("settings.hint_save")),
        ("Esc", &tr!("common.back")),
    ])
}
