//! Auftragsmodell und Persistenz als JSON im State-Verzeichnis.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

use crate::config::Profiles;
use crate::scan::ScanType;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemStatus {
    Pending,
    Running,
    Done,
    Skipped,
    Failed,
}

impl ItemStatus {
    pub fn symbol(self) -> &'static str {
        match self {
            ItemStatus::Pending => "·",
            ItemStatus::Running => "▶",
            ItemStatus::Done => "✔",
            ItemStatus::Skipped => "↷",
            ItemStatus::Failed => "✘",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ItemStatus::Pending => "wartet",
            ItemStatus::Running => "läuft",
            ItemStatus::Done => "fertig",
            ItemStatus::Skipped => "übersprungen",
            ItemStatus::Failed => "Fehler",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobItem {
    pub src: PathBuf,
    pub dest: PathBuf,
    pub scan: ScanType,
    pub duration: Option<f64>,
    pub status: ItemStatus,
    pub message: Option<String>,
    pub log: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub created: DateTime<Local>,
    pub target_dir: PathBuf,
    /// Profile zum Zeitpunkt des Starts (inkl. Änderungen in der TUI).
    pub profiles: Profiles,
    pub ffmpeg: String,
    pub items: Vec<JobItem>,
}

impl Job {
    pub fn new(target_dir: PathBuf, profiles: Profiles, ffmpeg: String, items: Vec<JobItem>) -> Self {
        let created = Local::now();
        Self {
            id: created.format("%Y%m%d-%H%M%S").to_string(),
            created,
            target_dir,
            profiles,
            ffmpeg,
            items,
        }
    }

    pub fn file_name(&self) -> String {
        format!("{}.json", self.id)
    }

    pub fn open_count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.status, ItemStatus::Pending | ItemStatus::Running))
            .count()
    }

    pub fn is_complete(&self) -> bool {
        self.open_count() == 0
    }

    /// Nach einem Absturz/Abbruch: laufende Einträge wieder auf "wartet" setzen.
    pub fn reset_running(&mut self) {
        for i in &mut self.items {
            if i.status == ItemStatus::Running {
                i.status = ItemStatus::Pending;
                i.message = Some("unterbrochen".into());
            }
        }
    }

    /// Schreibt atomar (tmp + rename).
    pub fn save(&self, jobs_dir: &Path) -> Result<()> {
        std::fs::create_dir_all(jobs_dir)?;
        let path = jobs_dir.join(self.file_name());
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    pub fn load(path: &Path) -> Result<Self> {
        let data = std::fs::read(path).with_context(|| format!("{} nicht lesbar", path.display()))?;
        serde_json::from_slice(&data).with_context(|| format!("{} fehlerhaft", path.display()))
    }
}

/// Alle unvollständigen Aufträge, neueste zuerst.
pub fn find_incomplete(jobs_dir: &Path) -> Vec<(PathBuf, Job)> {
    let Ok(rd) = std::fs::read_dir(jobs_dir) else {
        return Vec::new();
    };
    let mut jobs: Vec<(PathBuf, Job)> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|p| Job::load(&p).ok().map(|j| (p, j)))
        .filter(|(_, j)| !j.is_complete())
        .collect();
    jobs.sort_by_key(|a| std::cmp::Reverse(a.1.created));
    jobs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_load_and_find() {
        let dir = std::env::temp_dir().join(format!("mkv2hevc-jobs-{}", std::process::id()));
        let item = JobItem {
            src: "/a.mkv".into(),
            dest: "/b.mkv".into(),
            scan: ScanType::Progressive,
            duration: Some(10.0),
            status: ItemStatus::Running,
            message: None,
            log: None,
        };
        let job = Job::new("/out".into(), Profiles::default(), "ffmpeg".into(), vec![item]);
        job.save(&dir).unwrap();
        let found = find_incomplete(&dir);
        assert_eq!(found.len(), 1);
        let mut j = found[0].1.clone();
        j.reset_running();
        assert_eq!(j.items[0].status, ItemStatus::Pending);
        j.items[0].status = ItemStatus::Done;
        j.save(&dir).unwrap();
        assert!(find_incomplete(&dir).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
