//! Kleine UI-Bausteine: einzeiliges Eingabefeld, Hilfsfunktionen fürs Layout.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

#[derive(Debug, Clone, Default)]
pub struct TextInput {
    pub value: String,
    /// Cursor als Zeichenindex.
    cursor: usize,
}

impl TextInput {
    pub fn new(value: impl Into<String>) -> Self {
        let value = value.into();
        let cursor = value.chars().count();
        Self { value, cursor }
    }

    pub fn set(&mut self, value: impl Into<String>) {
        *self = Self::new(value);
    }

    fn byte_pos(&self, char_idx: usize) -> usize {
        self.value
            .char_indices()
            .nth(char_idx)
            .map(|(b, _)| b)
            .unwrap_or(self.value.len())
    }

    /// Verarbeitet Editiertasten. Gibt true zurück, wenn die Taste verbraucht wurde.
    pub fn handle(&mut self, key: &KeyEvent) -> bool {
        let len = self.value.chars().count();
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('u') if ctrl => {
                self.value.drain(..self.byte_pos(self.cursor));
                self.cursor = 0;
            }
            KeyCode::Char('a') if ctrl => self.cursor = 0,
            KeyCode::Char('e') if ctrl => self.cursor = len,
            KeyCode::Char(_) if ctrl => return false,
            KeyCode::Char(c) => {
                let b = self.byte_pos(self.cursor);
                self.value.insert(b, c);
                self.cursor += 1;
            }
            KeyCode::Backspace if self.cursor > 0 => {
                self.cursor -= 1;
                let b = self.byte_pos(self.cursor);
                self.value.remove(b);
            }
            KeyCode::Backspace => {}
            KeyCode::Delete if self.cursor < len => {
                let b = self.byte_pos(self.cursor);
                self.value.remove(b);
            }
            KeyCode::Delete => {}
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(len),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = len,
            _ => return false,
        }
        true
    }

    /// Zeichnet den Wert in eine Zeile; bei Fokus wird der Cursor gesetzt.
    pub fn render(&self, f: &mut Frame, area: Rect, focused: bool) {
        let width = area.width.saturating_sub(1) as usize;
        let skip = self.cursor.saturating_sub(width);
        let visible: String = self.value.chars().skip(skip).take(width + 1).collect();
        let style = if focused {
            Style::default().bg(Color::DarkGray)
        } else {
            Style::default()
        };
        f.render_widget(Paragraph::new(visible).style(style), area);
        if focused {
            f.set_cursor_position(Position::new(area.x + (self.cursor - skip) as u16, area.y));
        }
    }
}

pub fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h)
}

/// Fußzeile aus (Taste, Beschreibung)-Paaren.
pub fn hints(pairs: &[(&str, &str)]) -> Line<'static> {
    let mut spans = Vec::new();
    for (i, (k, d)) in pairs.iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(" · ", Style::default().fg(Color::DarkGray)));
        }
        spans.push(Span::styled(
            k.to_string(),
            Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::raw(format!(" {d}")));
    }
    Line::from(spans)
}

pub fn file_name(p: &std::path::Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

pub fn selected_style() -> Style {
    Style::default().bg(Color::Blue).fg(Color::White).add_modifier(Modifier::BOLD)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyEvent;

    fn k(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn editing_with_umlauts() {
        let mut t = TextInput::new("Bär");
        t.handle(&k(KeyCode::Left));
        t.handle(&k(KeyCode::Backspace));
        assert_eq!(t.value, "Br");
        t.handle(&k(KeyCode::Char('ö')));
        assert_eq!(t.value, "Bör");
        t.handle(&k(KeyCode::End));
        t.handle(&k(KeyCode::Char('!')));
        assert_eq!(t.value, "Bör!");
        t.handle(&k(KeyCode::Home));
        t.handle(&k(KeyCode::Delete));
        assert_eq!(t.value, "ör!");
    }
}
