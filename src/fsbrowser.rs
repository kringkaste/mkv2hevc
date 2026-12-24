//! Modell eines einfachen Dateibrowsers (ein Verzeichnis, Auswahl per ListState).

use std::path::{Path, PathBuf};

use ratatui::widgets::ListState;

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_mkv: bool,
}

pub struct FileBrowser {
    pub cwd: PathBuf,
    pub entries: Vec<Entry>,
    pub state: ListState,
    pub dirs_only: bool,
    pub show_hidden: bool,
    /// Auch Nicht-MKV-Dateien anzeigen.
    pub show_all: bool,
    pub error: Option<String>,
}

pub fn is_mkv(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mkv"))
}

impl FileBrowser {
    pub fn new(cwd: PathBuf, dirs_only: bool) -> Self {
        let mut b = Self {
            cwd,
            entries: Vec::new(),
            state: ListState::default(),
            dirs_only,
            show_hidden: false,
            show_all: false,
            error: None,
        };
        b.reload();
        b
    }

    pub fn reload(&mut self) {
        let prev = self.selected().map(|e| e.name.clone());
        self.entries.clear();
        self.error = None;
        if self.cwd.parent().is_some() {
            self.entries.push(Entry {
                name: "..".into(),
                path: self.cwd.parent().unwrap().to_path_buf(),
                is_dir: true,
                is_mkv: false,
            });
        }
        let mut items: Vec<Entry> = match std::fs::read_dir(&self.cwd) {
            Ok(rd) => rd
                .flatten()
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    if !self.show_hidden && name.starts_with('.') {
                        return None;
                    }
                    let path = e.path();
                    // Symlinks auflösen
                    let is_dir = std::fs::metadata(&path).map(|m| m.is_dir()).unwrap_or(false);
                    let mkv = !is_dir && is_mkv(&path);
                    if !is_dir && (self.dirs_only || (!mkv && !self.show_all)) {
                        return None;
                    }
                    Some(Entry { name, path, is_dir, is_mkv: mkv })
                })
                .collect(),
            Err(e) => {
                self.error = Some(e.to_string());
                Vec::new()
            }
        };
        items.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| natord::compare_ignore_case(&a.name, &b.name))
        });
        self.entries.extend(items);
        let idx = prev
            .and_then(|n| self.entries.iter().position(|e| e.name == n))
            // ohne vorherige Auswahl den ersten echten Eintrag statt ".." markieren
            .unwrap_or(usize::from(self.entries.len() > 1 && self.entries[0].name == ".."));
        self.state.select((!self.entries.is_empty()).then_some(idx));
    }

    pub fn selected(&self) -> Option<&Entry> {
        self.state.selected().and_then(|i| self.entries.get(i))
    }

    pub fn move_by(&mut self, delta: isize) {
        if self.entries.is_empty() {
            return;
        }
        let max = self.entries.len() as isize - 1;
        let cur = self.state.selected().unwrap_or(0) as isize;
        self.state.select(Some((cur + delta).clamp(0, max) as usize));
    }

    pub fn select_last(&mut self) {
        if !self.entries.is_empty() {
            self.state.select(Some(self.entries.len() - 1));
        }
    }

    pub fn cd(&mut self, dir: PathBuf) {
        self.cwd = dir;
        self.state.select(None);
        self.reload();
    }

    /// In das markierte Verzeichnis wechseln. Gibt false zurück, wenn es keins ist.
    pub fn enter(&mut self) -> bool {
        match self.selected() {
            Some(e) if e.name == ".." => {
                self.up();
                true
            }
            Some(e) if e.is_dir => {
                let p = e.path.clone();
                self.cd(p);
                true
            }
            _ => false,
        }
    }

    pub fn up(&mut self) {
        let Some(parent) = self.cwd.parent().map(Path::to_path_buf) else {
            return;
        };
        let came_from = self.cwd.file_name().map(|n| n.to_string_lossy().into_owned());
        self.cd(parent);
        if let Some(n) = came_from {
            self.select_name(&n);
        }
    }

    pub fn select_name(&mut self, name: &str) {
        if let Some(i) = self.entries.iter().position(|e| e.name == name) {
            self.state.select(Some(i));
        }
    }

    /// Alle MKVs im aktuellen Verzeichnis, natürlich sortiert.
    pub fn mkv_files(&self) -> Vec<PathBuf> {
        self.entries
            .iter()
            .filter(|e| e.is_mkv)
            .map(|e| e.path.clone())
            .collect()
    }
}
