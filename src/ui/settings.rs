//! Profile (progressiv / interlaced / telecined) ansehen und bearbeiten.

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

pub const FIELDS: [&str; 6] = ["Codec", "CRF", "Preset", "x265-params", "Videofilter", "Extra-Args"];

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
                return Err("Codec darf nicht leer sein".into());
            }
            p.video_codec = v.into();
        }
        1 => {
            let crf: f32 = v.replace(',', ".").parse().map_err(|_| format!("'{v}' ist keine Zahl"))?;
            if !(0.0..=51.0).contains(&crf) {
                return Err("CRF muss zwischen 0 und 51 liegen".into());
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
                    title: format!("{} – {}", Profiles::NAMES[profile], FIELDS[field]),
                    input: TextInput::new(value),
                    action: InputAction::EditSetting { profile, field },
                });
            }
            KeyCode::Char('a') => {
                // Wert der markierten Zelle in alle Profile übernehmen
                let v = field_value(self.cfg.profiles.by_index(s.col), s.row);
                for i in 0..3 {
                    let _ = apply_edit(&mut self.cfg.profiles, i, s.row, &v);
                }
                s.dirty = true;
                self.set_status(format!("{} in alle Profile übernommen", FIELDS[self.settings.row]));
            }
            _ => {}
        }
    }

    fn save_config(&mut self) {
        match self.cfg.save(&self.dirs.config) {
            Ok(()) => {
                self.settings.dirty = false;
                self.set_status(format!("Gespeichert in {}", self.dirs.config.display()));
            }
            Err(e) => self.message("Fehler", format!("{e:#}")),
        }
    }
}

pub fn draw(f: &mut Frame, area: Rect, app: &mut App) -> Line<'static> {
    let [table_area, cmd_area] = Layout::vertical([Constraint::Length(FIELDS.len() as u16 + 4), Constraint::Min(4)]).areas(area);
    let s = &app.settings;
    let header = Row::new(
        std::iter::once(Cell::from(""))
            .chain(Profiles::NAMES.iter().enumerate().map(|(i, n)| {
                let st = if i == s.col { Style::default().fg(Color::Yellow).bold().underlined() } else { Style::default().fg(Color::Yellow) };
                Cell::from(Span::styled(*n, st))
            }))
            .collect::<Vec<_>>(),
    );
    let rows: Vec<Row> = FIELDS
        .iter()
        .enumerate()
        .map(|(fi, name)| {
            let mut cells = vec![Cell::from(Span::styled(*name, Style::default().bold()))];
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
        format!(" Encoding-Profile (geändert, nicht gespeichert) – {} ", app.dirs.config.display())
    } else {
        format!(" Encoding-Profile – {} ", app.dirs.config.display())
    };
    let table = Table::new(
        rows,
        [Constraint::Length(13), Constraint::Fill(1), Constraint::Fill(1), Constraint::Fill(1)],
    )
    .header(header)
    .column_spacing(2)
    .block(Block::bordered().border_type(BorderType::Rounded).title(title));
    f.render_stateful_widget(table, table_area, &mut TableState::default());

    // Beispielaufruf für das markierte Profil
    let scan = match s.col {
        0 => ScanType::Progressive,
        1 => ScanType::Interlaced(FieldOrder::Tff),
        _ => ScanType::Telecined,
    };
    let args = build_args(
        app.cfg.profiles.by_index(s.col),
        scan,
        std::path::Path::new("<quelle>.mkv"),
        std::path::Path::new("<ziel>.mkv.part"),
    );
    let text = vec![
        Line::from(shell_line(&app.cfg.tools.ffmpeg, &args)),
        Line::from(""),
        Line::from(
            "Grau = von »progressiv« geerbt. {parity} im Filter wird durch tff/bff ersetzt. Extra-Args werden an Leerzeichen getrennt."
                .dark_gray(),
        ),
    ];
    f.render_widget(
        Paragraph::new(text)
            .wrap(Wrap { trim: false })
            .block(Block::bordered().border_type(BorderType::Rounded).title(format!(" ffmpeg-Aufruf ({scan}) "))),
        cmd_area,
    );

    hints(&[
        ("←↑↓→", "Zelle"),
        ("Enter", "bearbeiten"),
        ("a", "für alle Profile"),
        ("Ctrl+S", "in Config speichern"),
        ("Esc", "zurück"),
    ])
}
