//! Screen 4: watch the batch.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Cell, Gauge, Paragraph, Row, Table};

use super::analyze::scan_style;
use super::widgets::{file_name, hints, selected_style};
use crate::app::{Action, App};
use crate::job::ItemStatus;
use crate::probe::fmt_duration;

impl App {
    pub fn run_key(&mut self, key: KeyEvent) {
        let Some(run) = self.run.as_mut() else { return };
        let len = run.job.items.len();
        let cur = run.table.selected().unwrap_or(0);
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => run.table.select(Some(cur.saturating_sub(1))),
            KeyCode::Down | KeyCode::Char('j') => run.table.select(Some((cur + 1).min(len.saturating_sub(1)))),
            _ if run.finished.is_some() => match key.code {
                KeyCode::Enter | KeyCode::Esc => self.reset_after_run(),
                KeyCode::Char('q') => self.should_quit = true,
                _ => {}
            },
            KeyCode::Char('s') => {
                if let Some(i) = run.current {
                    let name = file_name(&run.job.items[i].src);
                    self.confirm(&tr!("run.skip"), tr!("run.skip_text", file = name), Action::SkipCurrent);
                }
            }
            KeyCode::Char('q') | KeyCode::Esc => self.confirm(
                &tr!("run.abort"),
                tr!("run.abort_text"),
                Action::AbortRun,
            ),
            _ => {}
        }
    }
}

fn fmt_eta(secs: f64) -> String {
    if secs.is_finite() && secs >= 0.0 { fmt_duration(secs) } else { "–".into() }
}

pub fn draw(f: &mut Frame, area: Rect, app: &mut App) -> Line<'static> {
    let Some(run) = app.run.as_mut() else { return Line::from("") };
    let [summary, overall, current, list, log] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(3),
        Constraint::Length(3),
        Constraint::Min(5),
        Constraint::Length(10),
    ])
    .areas(area);

    let items = &run.job.items;
    let count = |s: ItemStatus| items.iter().filter(|i| i.status == s).count();
    let (done, skipped, failed, pending) =
        (count(ItemStatus::Done), count(ItemStatus::Skipped), count(ItemStatus::Failed), count(ItemStatus::Pending));

    // Overall progress weighted by duration (skipped files do not count)
    let dur = |i: &crate::job::JobItem| i.duration.unwrap_or(0.0);
    let total: f64 = items.iter().filter(|i| i.status != ItemStatus::Skipped).map(dur).sum();
    let cur_done = run.progress.map(|p| p.out_time).unwrap_or(0.0);
    let done_secs: f64 = items.iter().filter(|i| matches!(i.status, ItemStatus::Done | ItemStatus::Failed)).map(dur).sum::<f64>() + cur_done;
    let ratio = if total > 0.0 { (done_secs / total).clamp(0.0, 1.0) } else { 0.0 };
    let speed = run.progress.map(|p| p.speed).unwrap_or(0.0);

    let state = match run.finished {
        None => Span::styled(tr!("run.state_running"), Style::default().fg(Color::Green).bold()),
        Some(false) => Span::styled(tr!("run.state_finished"), Style::default().fg(Color::Green).bold()),
        Some(true) => Span::styled(tr!("run.state_aborted"), Style::default().fg(Color::Yellow).bold()),
    };
    let summary_text = vec![
        Line::from(vec![
            Span::raw(format!("{}  →  {}   ", tr!("run.job", id = run.job.id), run.job.target_dir.display())),
            state,
        ]),
        Line::from(tr!(
            "run.counts",
            total = items.len(),
            done = done,
            skipped = skipped,
            failed = failed,
            pending = pending,
            runtime = fmt_duration(run.runtime.unwrap_or_else(|| run.started.elapsed()).as_secs_f64())
        )),
    ];
    f.render_widget(Paragraph::new(summary_text), summary);

    let overall_eta = if speed > 0.0 { (total - done_secs) / speed } else { f64::NAN };
    f.render_widget(
        Gauge::default()
            .block(Block::bordered().border_type(BorderType::Rounded).title(format!(" {} ", tr!("run.overall"))))
            .gauge_style(Style::default().fg(Color::Blue))
            .ratio(ratio)
            .label(format!("{:.1}%  ·  {}", ratio * 100.0, tr!("run.eta_about", eta = fmt_eta(overall_eta)))),
        overall,
    );

    let (cur_ratio, cur_label, cur_title) = match (run.current, run.progress) {
        (Some(i), p) => {
            let item = &items[i];
            let d = item.duration.unwrap_or(0.0);
            let p = p.unwrap_or_default();
            let r = if d > 0.0 { (p.out_time / d).clamp(0.0, 1.0) } else { 0.0 };
            let eta = if p.speed > 0.0 { (d - p.out_time) / p.speed } else { f64::NAN };
            (
                r,
                format!(
                    "{:.1}%  ·  {} / {}  ·  {:.0} fps  ·  {:.2}x  ·  {}",
                    r * 100.0,
                    fmt_duration(p.out_time),
                    fmt_duration(d),
                    p.fps,
                    p.speed,
                    tr!("run.eta", eta = fmt_eta(eta))
                ),
                format!(" {} → {} ", file_name(&item.src), crate::naming::display_rel(&item.dest, &run.job.target_dir)),
            )
        }
        (None, _) => (0.0, String::new(), format!(" {} ", tr!("run.current_file"))),
    };
    f.render_widget(
        Gauge::default()
            .block(Block::bordered().border_type(BorderType::Rounded).title(cur_title))
            .gauge_style(Style::default().fg(Color::Green))
            .ratio(cur_ratio)
            .label(cur_label),
        current,
    );

    let rows: Vec<Row> = items
        .iter()
        .enumerate()
        .map(|(i, it)| {
            let color = match it.status {
                ItemStatus::Done => Color::Green,
                ItemStatus::Running => Color::Cyan,
                ItemStatus::Failed => Color::Red,
                ItemStatus::Skipped => Color::Yellow,
                ItemStatus::Pending => Color::Gray,
            };
            Row::new(vec![
                Cell::from(format!("{}", i + 1)),
                Cell::from(Span::styled(format!("{} {}", it.status.symbol(), it.status.label()), Style::default().fg(color))),
                Cell::from(file_name(&it.src)),
                Cell::from(crate::naming::display_rel(&it.dest, &run.job.target_dir)),
                Cell::from(Span::styled(it.scan.to_string(), scan_style(it.scan))),
                Cell::from(it.duration.map(fmt_duration).unwrap_or_default()),
                Cell::from(it.message.clone().unwrap_or_default()),
            ])
        })
        .collect();
    let table = Table::new(
        rows,
        [
            Constraint::Length(3),
            Constraint::Length(15),
            Constraint::Percentage(22),
            Constraint::Percentage(28),
            Constraint::Length(14),
            Constraint::Length(8),
            Constraint::Fill(1),
        ],
    )
    .header(Row::new([
        "#".to_string(),
        "Status".into(),
        tr!("run.col_source"),
        tr!("run.col_target"),
        tr!("run.col_type"),
        tr!("run.col_duration"),
        tr!("run.col_message"),
    ]).style(Style::default().fg(Color::Yellow).bold()))
    .row_highlight_style(selected_style())
    .block(Block::bordered().border_type(BorderType::Rounded).title(format!(" {} ", tr!("run.files"))));
    f.render_stateful_widget(table, list, &mut run.table);

    // Log tail
    let height = log.height.saturating_sub(2) as usize;
    let mut lines: Vec<Line> = Vec::new();
    if !run.cmdline.is_empty() {
        lines.push(Line::from(run.cmdline.clone().dark_gray()));
    }
    let skip = run.log.len().saturating_sub(height.saturating_sub(lines.len()));
    lines.extend(run.log.iter().skip(skip).map(|l| Line::from(l.clone())));
    let log_title = match &run.log_path {
        Some(p) => format!(" {} – {} ", tr!("run.log"), p.display()),
        None => format!(" {} ", tr!("run.log")),
    };
    f.render_widget(
        Paragraph::new(lines).block(Block::bordered().border_type(BorderType::Rounded).title(log_title)),
        log,
    );

    if run.finished.is_some() {
        hints(&[("↑↓", &tr!("common.select")), ("Enter", &tr!("run.hint_new_job")), ("q", &tr!("common.quit"))])
    } else {
        hints(&[
            ("↑↓", &tr!("common.select")),
            ("s", &tr!("run.hint_skip")),
            ("q/Esc", &tr!("run.abort")),
            ("Ctrl+C", &tr!("run.hint_abort_quit")),
        ])
    }
}
