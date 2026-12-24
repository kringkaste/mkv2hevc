//! Screen 2: Scan-Typ-Erkennung pro Datei, mit manuellem Override.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Cell, Paragraph, Row, Table, Wrap};

use super::widgets::{file_name, hints, selected_style};
use crate::app::{AnalysisState, App, Screen};
use crate::probe::fmt_duration;
use crate::scan::{self, ScanType};

impl App {
    /// Dateien, deren verwendeter Typ von der Mehrheit ihres Verzeichnisses
    /// abweicht, mit dem Typ der Mehrheit.
    fn scan_outliers(&self) -> HashMap<PathBuf, ScanType> {
        let mut dirs: HashMap<&Path, Vec<(&PathBuf, ScanType)>> = HashMap::new();
        for p in &self.job_files {
            if let (Some(dir), Some(s)) = (p.parent(), self.analysis.get(p).and_then(|e| e.effective_scan())) {
                dirs.entry(dir).or_default().push((p, s));
            }
        }
        let mut out = HashMap::new();
        for files in dirs.values() {
            let types: Vec<ScanType> = files.iter().map(|f| f.1).collect();
            if let Some(m) = scan::majority(&types) {
                out.extend(files.iter().filter(|f| f.1 != m).map(|f| (f.0.clone(), m)));
            }
        }
        out
    }

    pub fn analyze_key(&mut self, key: KeyEvent) {
        let len = self.job_files.len();
        let cur = self.analyze_state.selected().unwrap_or(0).min(len.saturating_sub(1));
        match key.code {
            KeyCode::Esc | KeyCode::Char('b') => self.screen = Screen::Browser,
            KeyCode::Char('q') => self.request_quit(),
            KeyCode::Up | KeyCode::Char('k') => self.analyze_state.select(Some(cur.saturating_sub(1))),
            KeyCode::Down | KeyCode::Char('j') => self.analyze_state.select(Some((cur + 1).min(len.saturating_sub(1)))),
            KeyCode::Char('t') | KeyCode::Char(' ') => {
                if let Some(e) = self.job_files.get(cur).and_then(|p| self.analysis.get_mut(p)) {
                    e.override_scan = next_override(e.override_scan);
                }
            }
            KeyCode::Char('T') => {
                // Override der markierten Zeile auf alle Dateien übertragen
                let ov = self.job_files.get(cur).and_then(|p| self.analysis.get(p)).and_then(|e| e.override_scan);
                for p in &self.job_files {
                    if let Some(e) = self.analysis.get_mut(p) {
                        e.override_scan = ov;
                    }
                }
                self.set_status("Override auf alle Dateien übertragen");
            }
            KeyCode::Char('r') => {
                if let Some(p) = self.job_files.get(cur).cloned() {
                    self.queue_analysis(p);
                }
            }
            KeyCode::Char('p') => {
                self.settings.return_to = Screen::Analyze;
                self.screen = Screen::Settings;
            }
            KeyCode::Char('n') | KeyCode::Enter => {
                if self.analysis_complete() {
                    self.screen = Screen::Target;
                } else {
                    self.set_status("Analyse noch nicht abgeschlossen (oder Fehler ohne Override)");
                }
            }
            _ => {}
        }
    }
}

/// Auto → progressiv → interlaced TFF → interlaced BFF → telecined → Auto
fn next_override(cur: Option<ScanType>) -> Option<ScanType> {
    match cur {
        None => Some(ScanType::ALL[0]),
        Some(s) => {
            let i = ScanType::ALL.iter().position(|x| *x == s).unwrap_or(0);
            ScanType::ALL.get(i + 1).copied()
        }
    }
}

pub fn draw(f: &mut Frame, area: Rect, app: &mut App) -> Line<'static> {
    let [table_area, detail] = Layout::vertical([Constraint::Min(5), Constraint::Length(8)]).areas(area);
    let outliers = app.scan_outliers();

    let done = app
        .job_files
        .iter()
        .filter(|p| app.analysis.get(*p).is_some_and(|e| matches!(e.state, AnalysisState::Done(..) | AnalysisState::Failed(_))))
        .count();

    let header = Row::new(["#", "Datei", "Dauer", "Video", "fps", "Audio", "UT", "Erkannt", "Verwendet"])
        .style(Style::default().fg(Color::Yellow).bold());
    let rows: Vec<Row> = app
        .job_files
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let e = app.analysis.get(p);
            let (dur, video, fps, audio, subs, detected) = match e.map(|e| &e.state) {
                Some(AnalysisState::Done(info, det)) => {
                    let v = info.video.as_ref();
                    (
                        info.duration.map(fmt_duration).unwrap_or_default(),
                        v.map(|v| format!("{} {}x{}", v.codec, v.width, v.height)).unwrap_or_default(),
                        v.and_then(|v| v.fps()).map(|f| format!("{f:.2}")).unwrap_or_default(),
                        info.audio.len().to_string(),
                        info.subtitles.len().to_string(),
                        if det.uncertain {
                            Span::styled(format!("{} ?", det.detected), Style::default().fg(Color::LightRed))
                        } else {
                            Span::raw(det.detected.to_string())
                        },
                    )
                }
                Some(AnalysisState::Running) => Default::default(),
                Some(AnalysisState::Failed(_)) => (String::new(), String::new(), String::new(), String::new(), String::new(), Span::styled("Fehler", Style::default().fg(Color::Red))),
                _ => Default::default(),
            };
            let detected = match e.map(|e| &e.state) {
                Some(AnalysisState::Running) => Span::styled("analysiere …", Style::default().fg(Color::Cyan)),
                Some(AnalysisState::Queued) | None => Span::styled("wartet", Style::default().fg(Color::DarkGray)),
                _ => detected,
            };
            let mark = if outliers.contains_key(p) { "≠ " } else { "" };
            let used = match e {
                Some(e) if e.override_scan.is_some() => {
                    Span::styled(format!("{mark}{} (manuell)", e.override_scan.unwrap()), Style::default().fg(Color::Magenta).bold())
                }
                Some(e) => match e.effective_scan() {
                    Some(s) => Span::styled(format!("{mark}{s}"), scan_style(s)),
                    None => Span::raw(""),
                },
                None => Span::raw(""),
            };
            Row::new(vec![
                Cell::from(format!("{}", i + 1)),
                Cell::from(file_name(p)),
                Cell::from(dur),
                Cell::from(video),
                Cell::from(fps),
                Cell::from(audio),
                Cell::from(subs),
                Cell::from(detected),
                Cell::from(used),
            ])
        })
        .collect();
    let table = Table::new(
        rows,
        [
            Constraint::Length(3),
            Constraint::Fill(1),
            Constraint::Length(8),
            Constraint::Length(20),
            Constraint::Length(6),
            Constraint::Length(5),
            Constraint::Length(3),
            Constraint::Length(17),
            Constraint::Length(27),
        ],
    )
    .header(header)
    .row_highlight_style(selected_style())
    .block(
        Block::bordered()
            .border_type(BorderType::Rounded)
            .title(if outliers.is_empty() {
                format!(" Analyse {done}/{} ", app.job_files.len())
            } else {
                format!(" Analyse {done}/{} – ≠ {} weichen vom übrigen Verzeichnis ab ", app.job_files.len(), outliers.len())
            }),
    );
    f.render_stateful_widget(table, table_area, &mut app.analyze_state);

    // Details zur markierten Zeile
    let sel = app.analyze_state.selected().and_then(|i| app.job_files.get(i));
    let mut lines: Vec<Line> = match sel.and_then(|p| app.analysis.get(p)).map(|e| &e.state) {
        Some(AnalysisState::Done(info, det)) => {
            let mut l = vec![Line::from(det.note.clone())];
            if det.samples.len() > 1 {
                let parts: Vec<String> = det
                    .samples
                    .iter()
                    .map(|s| {
                        let t = s.scan.map(|t| t.to_string()).unwrap_or_else(|| "nicht auswertbar".into());
                        format!("{:.0}%: {t}", s.position * 100.0)
                    })
                    .collect();
                l.push(Line::from(format!("Stichproben: {}", parts.join("  ·  "))));
            }
            if let Some(s) = det.idet {
                l.push(Line::from(format!(
                    "Multi frame: TFF {}  BFF {}  progressiv {}  unbestimmt {}   Wiederholte Felder: keine {}  oben {}  unten {}",
                    s.tff, s.bff, s.progressive, s.undetermined, s.rep_neither, s.rep_top, s.rep_bottom
                )));
            }
            l.push(Line::from(format!(
                "ffprobe field_order: {}",
                info.video.as_ref().and_then(|v| v.field_order.clone()).unwrap_or_else(|| "–".into())
            )));
            l
        }
        Some(AnalysisState::Failed(e)) => vec![Line::from(Span::styled(e.clone(), Style::default().fg(Color::Red)))],
        _ => vec![],
    };
    if let Some(m) = sel.and_then(|p| outliers.get(p)) {
        let text = format!("≠ Die meisten Dateien in diesem Verzeichnis sind {m} – bitte prüfen, mit t ändern");
        lines.insert(0, Line::from(Span::styled(text, Style::default().fg(Color::LightRed))));
    }
    f.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(Block::bordered().border_type(BorderType::Rounded).title(" Details ")),
        detail,
    );

    hints(&[
        ("↑↓", "Auswahl"),
        ("t", "Typ ändern"),
        ("T", "Typ für alle"),
        ("r", "neu analysieren"),
        ("p", "Profile"),
        ("Esc", "zurück"),
        ("n", "weiter"),
    ])
}

pub fn scan_style(s: ScanType) -> Style {
    match s {
        ScanType::Progressive => Style::default().fg(Color::Green),
        ScanType::Interlaced(_) => Style::default().fg(Color::Yellow),
        ScanType::Telecined => Style::default().fg(Color::LightRed),
    }
}
