//! Benennungs-Templates: `{title} - S{season:02}E{index:02}`.
//!
//! Platzhalter: `{title}`, `{season}`, `{index}`, `{src}` (Quelldateiname ohne
//! Endung). Zahlen können mit `:0N` auf N Stellen aufgefüllt werden.
//! `{{` und `}}` stehen für literale Klammern. `.mkv` wird angehängt.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct NameContext<'a> {
    pub title: &'a str,
    pub season: u32,
    pub index: u32,
    pub src: &'a str,
}

enum Value<'a> {
    Str(&'a str),
    Num(u32),
}

pub fn render(template: &str, ctx: &NameContext) -> Result<String, String> {
    let mut out = String::new();
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                out.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                out.push('}');
            }
            '{' => {
                let mut spec = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some(c) => spec.push(c),
                        None => return Err("nicht geschlossene '{'".into()),
                    }
                }
                let (name, fmt) = match spec.split_once(':') {
                    Some((n, f)) => (n.trim(), Some(f.trim())),
                    None => (spec.trim(), None),
                };
                let value = match name {
                    "title" => Value::Str(ctx.title),
                    "src" => Value::Str(ctx.src),
                    "season" => Value::Num(ctx.season),
                    "index" => Value::Num(ctx.index),
                    other => return Err(format!("unbekannter Platzhalter {{{other}}}")),
                };
                match (value, fmt) {
                    (Value::Str(s), None) => out.push_str(s),
                    (Value::Num(n), None) => out.push_str(&n.to_string()),
                    (Value::Num(n), Some(f)) => {
                        let width: usize = f
                            .trim_start_matches('0')
                            .parse()
                            .map_err(|_| format!("ungültiges Format ':{f}'"))?;
                        out.push_str(&format!("{n:0width$}"));
                    }
                    (Value::Str(_), Some(f)) => {
                        return Err(format!("Format ':{f}' nur für Zahlen"));
                    }
                }
            }
            '}' => return Err("einzelne '}' (als '}}' schreiben)".into()),
            c => out.push(c),
        }
    }
    Ok(out)
}

/// Erster Template-Platzhalter in `s`, z.B. `{season:02}`. Andere geschweifte
/// Klammern sind in Verzeichnisnamen erlaubt und werden ignoriert.
pub fn find_placeholder(s: &str) -> Option<&str> {
    s.match_indices('{').find_map(|(start, _)| {
        let len = s[start..].find('}')?;
        let name = s[start + 1..start + len].split(':').next()?.trim();
        ["title", "season", "index", "src"].contains(&name).then(|| &s[start..=start + len])
    })
}

/// Hinweis, falls im Zielverzeichnis ein Platzhalter steht.
pub fn check_target_dir(s: &str) -> Result<(), String> {
    match find_placeholder(s) {
        Some(p) => Err(format!("Platzhalter {p} gehört ins Template, nicht ins Zielverzeichnis.")),
        None => Ok(()),
    }
}

/// Macht aus einem gerenderten Namen einen gültigen Dateinamen.
pub fn sanitize(name: &str, windows_safe: bool) -> String {
    let mut s: String = name
        .chars()
        .map(|c| match c {
            '/' | '\0' => '-',
            '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' if windows_safe => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    // Mehrfache Leerzeichen zusammenfassen, Ränder säubern
    while s.contains("  ") {
        s = s.replace("  ", " ");
    }
    let s = s.trim().trim_end_matches('.').trim().to_string();
    if s == "." || s == ".." { String::new() } else { s }
}

/// Zerlegt einen gerenderten Namen an '/' in Unterverzeichnisse + Dateiname.
/// Jeder Teil wird gesäubert; leere Teile und ".." sind nicht erlaubt.
pub fn relative_path(rendered: &str, windows_safe: bool) -> Result<PathBuf, String> {
    let mut rel = PathBuf::new();
    for part in rendered.split('/') {
        let clean = sanitize(part, windows_safe);
        if clean.is_empty() {
            return Err(if rendered.split('/').count() > 1 {
                "leerer oder ungültiger Pfadteil".into()
            } else {
                "leerer Dateiname".into()
            });
        }
        rel.push(clean);
    }
    Ok(rel)
}

/// Zielpfad relativ zum Zielverzeichnis für die Anzeige.
pub fn display_rel(dest: &Path, base: &Path) -> String {
    dest.strip_prefix(base).unwrap_or(dest).display().to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Conflict {
    /// Zieldatei existiert bereits.
    Exists,
    /// Ein anderer Eintrag im Auftrag ergibt denselben Namen.
    Duplicate,
}

#[derive(Debug, Clone)]
pub struct PlannedName {
    pub dest: Result<PathBuf, String>,
    pub conflict: Option<Conflict>,
}

#[derive(Clone, Copy)]
pub enum Titles<'a> {
    /// Serie: ein Titel für alle Dateien.
    All(&'a str),
    /// Filme: ein Titel pro Quelle, in Auftragsreihenfolge.
    Each(&'a [String]),
}

impl<'a> Titles<'a> {
    fn get(&self, i: usize) -> &'a str {
        match self {
            Titles::All(t) => t,
            Titles::Each(v) => v.get(i).map(String::as_str).unwrap_or(""),
        }
    }
}

/// Titelvorschlag für einen Film aus dem Pfad. MakeMKV hängt `_tNN` an; bleibt
/// davor nur ein Kürzel (`A1`, `title`) übrig, zählt der Verzeichnisname.
/// Verzeichnisse wie `dvd1` werden dabei übersprungen.
pub fn suggest_title(src: &Path) -> String {
    let clean = |s: &str| s.replace('_', " ").split_whitespace().collect::<Vec<_>>().join(" ");
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let base = match stem.rsplit_once("_t") {
        Some((b, n)) if n.len() >= 2 && n.chars().all(|c| c.is_ascii_digit()) => {
            if b.chars().count() > 3 && !b.eq_ignore_ascii_case("title") {
                return clean(b);
            }
            b
        }
        _ => return clean(&stem),
    };
    let is_disc = |n: &str| {
        let n = n.to_lowercase();
        ["dvd", "disc", "disk", "cd"].iter().any(|p| {
            n.strip_prefix(p).is_some_and(|r| r.chars().all(|c| c.is_ascii_digit() || " _-".contains(c)))
        })
    };
    src.ancestors()
        .skip(1)
        .filter_map(|d| d.file_name())
        .map(|n| n.to_string_lossy())
        .find(|n| !is_disc(n))
        .map(|n| clean(&n))
        .unwrap_or_else(|| clean(base))
}

pub struct NamingInput<'a> {
    pub template: &'a str,
    pub titles: Titles<'a>,
    pub windows_safe: bool,
}

/// Berechnet die Zielnamen aller Quellen in Auftragsreihenfolge.
/// `numbers` enthält (Staffel, Folge) pro Quelle (siehe `joblist::numbers`).
pub fn plan(sources: &[PathBuf], numbers: &[(u32, u32)], dir: &Path, input: &NamingInput) -> Vec<PlannedName> {
    let mut planned: Vec<PlannedName> = sources
        .iter()
        .zip(numbers)
        .enumerate()
        .map(|(i, (src, &(season, index)))| {
            let stem = src.file_stem().map(|s| s.to_string_lossy()).unwrap_or_default();
            // '/' in Werten ist kein Verzeichnistrenner – nur '/' im Template selbst
            let title = input.titles.get(i).replace('/', "-");
            let stem = stem.replace('/', "-");
            let ctx = NameContext {
                title: &title,
                season,
                index,
                src: &stem,
            };
            let dest = render(input.template, &ctx).and_then(|n| relative_path(&n, input.windows_safe)).map(|rel| {
                let mut p = dir.join(rel);
                let name = format!("{}.mkv", p.file_name().unwrap_or_default().to_string_lossy());
                p.set_file_name(name);
                p
            });
            PlannedName { dest, conflict: None }
        })
        .collect();

    let mut counts: HashMap<PathBuf, usize> = HashMap::new();
    for p in &planned {
        if let Ok(d) = &p.dest {
            *counts.entry(d.clone()).or_default() += 1;
        }
    }
    for p in &mut planned {
        if let Ok(d) = &p.dest {
            p.conflict = if counts[d] > 1 {
                Some(Conflict::Duplicate)
            } else if d.exists() {
                Some(Conflict::Exists)
            } else {
                None
            };
        }
    }
    planned
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> NameContext<'static> {
        NameContext {
            title: "Der Prinz",
            season: 1,
            index: 7,
            src: "title_t03",
        }
    }

    #[test]
    fn renders_placeholders() {
        assert_eq!(
            render("{title} - S{season:02}E{index:02}", &ctx()).unwrap(),
            "Der Prinz - S01E07"
        );
        assert_eq!(render("{src}_{index:3}", &ctx()).unwrap(), "title_t03_007");
        assert_eq!(render("{{x}} {index}", &ctx()).unwrap(), "{x} 7");
    }

    #[test]
    fn render_errors() {
        assert!(render("{foo}", &ctx()).is_err());
        assert!(render("{title", &ctx()).is_err());
        assert!(render("{title:02}", &ctx()).is_err());
        assert!(render("a } b", &ctx()).is_err());
    }

    #[test]
    fn placeholder_in_target_dir() {
        assert_eq!(find_placeholder("/srv/Shows/Season {season:02}"), Some("{season:02}"));
        assert_eq!(find_placeholder("/srv/{x}/{ title }/a"), Some("{ title }"));
        assert_eq!(find_placeholder("/srv/{tvdb-123}/Season 01"), None);
        assert_eq!(find_placeholder("/srv/offen {season"), None);
        assert!(check_target_dir("/srv/{index}").unwrap_err().contains("{index} gehört ins Template"));
        assert!(check_target_dir("/srv/Fünf Freunde").is_ok());
    }

    #[test]
    fn sanitizing() {
        assert_eq!(sanitize("Star Trek: TNG / Teil 1", true), "Star Trek- TNG - Teil 1");
        assert_eq!(sanitize("Star Trek: TNG", false), "Star Trek: TNG");
        assert_eq!(sanitize("  ..  ", true), "");
        assert_eq!(sanitize("Ende.", true), "Ende");
    }

    #[test]
    fn subdirectories() {
        assert_eq!(relative_path("Season 01/X - S01E01", true).unwrap(), PathBuf::from("Season 01/X - S01E01"));
        assert!(relative_path("a//b", true).is_err());
        assert!(relative_path("../b", true).is_err());
        assert!(relative_path("a/", true).is_err());
        let srcs = vec![PathBuf::from("/a/t1.mkv")];
        let input = NamingInput { template: "{title}/Season {season:02}/{title} - S{season:02}E{index:02}", titles: Titles::All("AC/DC"), windows_safe: true };
        let p = plan(&srcs, &[(2, 3)], Path::new("/out"), &input);
        assert_eq!(p[0].dest.as_ref().unwrap(), &PathBuf::from("/out/AC-DC/Season 02/AC-DC - S02E03.mkv"));
        assert_eq!(display_rel(p[0].dest.as_ref().unwrap(), Path::new("/out")), "AC-DC/Season 02/AC-DC - S02E03.mkv");
    }

    #[test]
    fn movie_titles() {
        let srcs = vec![PathBuf::from("/a/t1.mkv"), PathBuf::from("/a/t2.mkv")];
        let titles = ["Film A (1974)".to_string(), "Film B".to_string()];
        let input = NamingInput { template: "{title}/{title}", titles: Titles::Each(&titles), windows_safe: true };
        let p = plan(&srcs, &[(1, 1), (1, 2)], Path::new("/out"), &input);
        assert_eq!(p[0].dest.as_ref().unwrap(), &PathBuf::from("/out/Film A (1974)/Film A (1974).mkv"));
        assert_eq!(p[1].dest.as_ref().unwrap(), &PathBuf::from("/out/Film B/Film B.mkv"));
    }

    #[test]
    fn title_suggestions() {
        let t = |p: &str| suggest_title(Path::new(p));
        assert_eq!(t("/in/Der_Clou_t00.mkv"), "Der Clou");
        assert_eq!(t("/in/Der Clou (1973).mkv"), "Der Clou (1973)");
        assert_eq!(t("/in/Der Clou/A1_t00.mkv"), "Der Clou");
        assert_eq!(t("/in/Der_Clou/dvd1/title_t01.mkv"), "Der Clou");
        assert_eq!(t("/A1_t00.mkv"), "A1");
    }

    #[test]
    fn plan_detects_duplicates_and_existing() {
        let dir = std::env::temp_dir().join(format!("mkv2hevc-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("X - 2.mkv"), b"").unwrap();
        let srcs = vec![PathBuf::from("/a/t1.mkv"), PathBuf::from("/a/t2.mkv"), PathBuf::from("/a/t3.mkv")];
        let nums = [(1, 1), (1, 2), (1, 3)];
        let input = NamingInput { template: "{title} - {index}", titles: Titles::All("X"), windows_safe: true };
        let p = plan(&srcs, &nums, &dir, &input);
        assert_eq!(p[0].conflict, None);
        assert_eq!(p[1].conflict, Some(Conflict::Exists));
        assert_eq!(p[2].dest.as_ref().unwrap(), &dir.join("X - 3.mkv"));

        // Staffelwechsel: gleiche Folgennummer, andere Staffel -> kein Duplikat
        let nums = [(1, 1), (2, 1), (2, 2)];
        let input2 = NamingInput { template: "{title} S{season:02}E{index:02}", ..input };
        let p = plan(&srcs, &nums, &dir, &input2);
        assert!(p.iter().all(|x| x.conflict.is_none()));
        assert_eq!(p[1].dest.as_ref().unwrap(), &dir.join("X S02E01.mkv"));

        let input = NamingInput { template: "{title}", ..input };
        let p = plan(&srcs, &nums, &dir, &input);
        assert!(p.iter().all(|x| x.conflict == Some(Conflict::Duplicate)));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
