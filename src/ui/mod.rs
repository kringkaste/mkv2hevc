//! Drawing: frame (header/footer), screens, dialogs.

pub mod analyze;
pub mod browser;
pub mod run;
pub mod settings;
pub mod target;
pub mod widgets;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph, Wrap};

use crate::app::{App, Dialog, Screen};
use crate::job::ItemStatus;
use widgets::centered;

pub fn draw(f: &mut Frame, app: &mut App) {
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(5),
        Constraint::Length(1),
    ])
    .areas(f.area());

    draw_header(f, header, app);
    let hints = match app.screen {
        Screen::Browser => browser::draw(f, body, app),
        Screen::Analyze => analyze::draw(f, body, app),
        Screen::Target => target::draw(f, body, app),
        Screen::Settings => settings::draw(f, body, app),
        Screen::Run => run::draw(f, body, app),
    };
    let footer_line = match &app.status {
        Some((msg, _)) => Line::from(Span::styled(msg.clone(), Style::default().fg(Color::Cyan).bold())),
        None => hints,
    };
    f.render_widget(Paragraph::new(footer_line), footer);
    draw_dialog(f, app);
}

fn draw_header(f: &mut Frame, area: Rect, app: &App) {
    let steps = [
        (Screen::Browser, tr!("header.select")),
        (Screen::Analyze, tr!("header.analyze")),
        (Screen::Target, tr!("header.target")),
        (Screen::Run, tr!("header.run")),
    ];
    let mut spans = vec![Span::styled(" mkv2hevc ", Style::default().bg(Color::Magenta).fg(Color::Black).bold()), Span::raw("  ")];
    for (i, (s, label)) in steps.iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(" › ", Style::default().fg(Color::DarkGray)));
        }
        let active = app.screen == *s || (app.screen == Screen::Settings && *s == app.settings.return_to);
        let style = if active {
            Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Gray)
        };
        spans.push(Span::styled(label.clone(), style));
    }
    if app.screen == Screen::Settings {
        spans.push(Span::styled(format!("  [{}]", tr!("common.profiles")), Style::default().fg(Color::Yellow).bold()));
    }
    if let Some(run) = &app.run
        && app.screen != Screen::Run
        && run.finished.is_none()
    {
        spans.push(Span::styled(format!("  ● {}", tr!("header.batch_running")), Style::default().fg(Color::Green)));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn dialog_block(title: &str) -> Block<'_> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::Yellow))
        .title(format!(" {title} "))
}

fn draw_dialog(f: &mut Frame, app: &App) {
    let Some(d) = &app.dialog else { return };
    let area = f.area();
    match d {
        Dialog::Message { title, text } => {
            let r = centered(area, 90, dialog_height(text, 88));
            f.render_widget(Clear, r);
            let t = Text::from(format!("{text}\n\n[Enter] OK"));
            f.render_widget(Paragraph::new(t).wrap(Wrap { trim: false }).block(dialog_block(title)), r);
        }
        Dialog::Confirm { title, text, .. } => {
            let r = centered(area, 90, dialog_height(text, 88));
            f.render_widget(Clear, r);
            let t = Text::from(format!("{text}\n\n{}", tr!("dialog.confirm")));
            f.render_widget(Paragraph::new(t).wrap(Wrap { trim: false }).block(dialog_block(title)), r);
        }
        Dialog::Input { title, input, .. } => {
            let r = centered(area, 80, 5);
            f.render_widget(Clear, r);
            let block = dialog_block(title);
            let inner = block.inner(r);
            f.render_widget(block, r);
            let [field, help] = Layout::vertical([Constraint::Length(1), Constraint::Length(2)]).areas(inner);
            input.render(f, field, true);
            f.render_widget(
                Paragraph::new(vec![Line::raw(""), Line::from(tr!("dialog.input")).fg(Color::DarkGray)]),
                help,
            );
        }
        Dialog::Resume { job, .. } => {
            let done = job.items.iter().filter(|i| i.status == ItemStatus::Done).count();
            let text = tr!(
                "dialog.resume_text",
                date = job.created.format(&tr!("dialog.date_format")),
                target = job.target_dir.display(),
                total = job.items.len(),
                done = done,
                open = job.open_count()
            );
            let r = centered(area, 90, 11);
            f.render_widget(Clear, r);
            f.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }).block(dialog_block(&tr!("dialog.resume"))), r);
        }
    }
}

/// Dialog height including line wraps, border and key line.
fn dialog_height(text: &str, width: usize) -> u16 {
    let lines: usize = text.lines().map(|l| l.chars().count().max(1).div_ceil(width)).sum();
    lines as u16 + 4
}
