//! Auftragsliste vor dem Start: Dateien und Staffel-Trenner in Reihenfolge.
//!
//! Nummerierung: Die erste Staffel beginnt bei `start_season` mit Folge
//! `start_index`. Jeder Trenner erhöht die Staffel um 1 und setzt die Folge auf 1 zurück.

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobEntry {
    File(PathBuf),
    SeasonBreak,
}

impl JobEntry {
    pub fn path(&self) -> Option<&PathBuf> {
        match self {
            JobEntry::File(p) => Some(p),
            JobEntry::SeasonBreak => None,
        }
    }
}

/// Nur die Dateien, in Reihenfolge.
pub fn files(entries: &[JobEntry]) -> Vec<PathBuf> {
    entries.iter().filter_map(|e| e.path().cloned()).collect()
}

/// (Staffel, Folge) für jede Datei, parallel zu [`files`].
pub fn numbers(entries: &[JobEntry], start_season: u32, start_index: u32) -> Vec<(u32, u32)> {
    let mut season = start_season;
    let mut index = start_index;
    let mut out = Vec::new();
    for e in entries {
        match e {
            JobEntry::File(_) => {
                out.push((season, index));
                index += 1;
            }
            JobEntry::SeasonBreak => {
                season += 1;
                index = 1;
            }
        }
    }
    out
}

/// Staffelnummer, die nach dem Trenner an Position `pos` beginnt.
pub fn season_after_break(entries: &[JobEntry], pos: usize, start_season: u32) -> u32 {
    start_season
        + entries[..=pos.min(entries.len().saturating_sub(1))]
            .iter()
            .filter(|e| **e == JobEntry::SeasonBreak)
            .count() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(n: &str) -> JobEntry {
        JobEntry::File(PathBuf::from(n))
    }

    #[test]
    fn numbering_with_breaks() {
        let e = vec![f("a"), f("b"), JobEntry::SeasonBreak, f("c"), f("d"), JobEntry::SeasonBreak, f("e")];
        assert_eq!(numbers(&e, 1, 1), vec![(1, 1), (1, 2), (2, 1), (2, 2), (3, 1)]);
        // Startindex gilt nur für die erste Staffel
        assert_eq!(numbers(&e, 3, 7), vec![(3, 7), (3, 8), (4, 1), (4, 2), (5, 1)]);
        assert_eq!(files(&e).len(), 5);
        assert_eq!(season_after_break(&e, 2, 1), 2);
        assert_eq!(season_after_break(&e, 5, 1), 3);
    }

    #[test]
    fn without_breaks() {
        assert_eq!(numbers(&[f("a"), f("b")], 2, 5), vec![(2, 5), (2, 6)]);
    }
}
