//! UI language: set in the config or taken from the system locale.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// Follow `LC_ALL`, `LC_MESSAGES`, `LANG`.
    #[default]
    Auto,
    De,
    En,
}

pub fn init(language: Language) {
    let locale = match language {
        Language::Auto => from_env(|k| std::env::var(k).ok()),
        Language::De => "de",
        Language::En => "en",
    };
    rust_i18n::set_locale(locale);
}

/// The first non-empty variable decides; anything but German means English.
fn from_env(get: impl Fn(&str) -> Option<String>) -> &'static str {
    let value = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().filter_map(get).find(|v| !v.is_empty());
    match value.as_deref().and_then(|v| v.split(['_', '.', '@']).next()) {
        Some("de") => "de",
        _ => "en",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    const EN: &str = include_str!("../locales/en.toml");
    const DE: &str = include_str!("../locales/de.toml");

    /// Flat map `section.key` -> text.
    fn load(s: &str) -> BTreeMap<String, String> {
        let sections: BTreeMap<String, BTreeMap<String, String>> = toml::from_str(s).unwrap();
        sections
            .into_iter()
            .flat_map(|(sec, keys)| keys.into_iter().map(move |(k, v)| (format!("{sec}.{k}"), v)))
            .collect()
    }

    fn placeholders(s: &str) -> BTreeSet<&str> {
        s.split("%{").skip(1).filter_map(|p| p.split('}').next()).collect()
    }

    /// Source text of every `tr!(...)` call, without the macro name.
    fn calls(dir: &Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                calls(&p, out);
            } else if !p.ends_with("i18n.rs") {
                let src = std::fs::read_to_string(&p).unwrap();
                // `include_str!(` ends in the same characters
                let src = src.replace("include_str!", "");
                // calls may be nested, so look at the full rest of the file each time
                for (i, m) in src.match_indices("tr!(") {
                    let part = &src[i + m.len()..];
                    // the macro definition itself has no key
                    let Some(part) = part.trim_start().strip_prefix('"') else { continue };
                    let mut depth = 1;
                    let end = part.find(|c| {
                        depth += match c {
                            '(' => 1,
                            ')' => -1,
                            _ => 0,
                        };
                        depth == 0
                    });
                    out.push(part[..end.unwrap()].to_string());
                }
            }
        }
    }

    #[test]
    fn locales_match() {
        let (en, de) = (load(EN), load(DE));
        assert_eq!(en.keys().collect::<Vec<_>>(), de.keys().collect::<Vec<_>>());
        for (k, v) in &en {
            assert!(!v.is_empty() && !de[k].is_empty(), "{k}");
            assert_eq!(placeholders(v), placeholders(&de[k]), "{k}");
        }
    }

    #[test]
    fn keys_and_arguments_match_source() {
        let en = load(EN);
        let mut found = Vec::new();
        calls(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut found);
        let mut used = BTreeSet::new();
        for call in &found {
            let (key, args) = call.split_once('"').unwrap();
            let text = en.get(key).unwrap_or_else(|| panic!("missing key {key}"));
            for p in placeholders(text) {
                assert!(args.contains(&format!("{p} = ")), "{key}: argument {p} missing");
            }
            used.insert(key);
        }
        let unused: Vec<_> = en.keys().filter(|k| !used.contains(k.as_str())).collect();
        assert!(unused.is_empty(), "unused keys: {unused:?}");
    }

    #[test]
    fn notification_titles_are_ascii() {
        for map in [load(EN), load(DE)] {
            assert!(map.iter().filter(|(k, _)| k.starts_with("notify.title_")).all(|(_, v)| v.is_ascii()));
        }
    }

    #[test]
    fn language_from_environment() {
        let lang = |vars: &[(&str, &str)]| {
            from_env(|k| vars.iter().find(|v| v.0 == k).map(|v| v.1.to_string()))
        };
        assert_eq!(lang(&[("LANG", "de_DE.UTF-8")]), "de");
        assert_eq!(lang(&[("LANG", "de_DE.UTF-8"), ("LC_ALL", "en_US.UTF-8")]), "en");
        assert_eq!(lang(&[("LC_ALL", ""), ("LANG", "de")]), "de");
        assert_eq!(lang(&[("LANG", "C.UTF-8")]), "en");
        assert_eq!(lang(&[]), "en");
    }

    #[test]
    fn translates() {
        assert_eq!(rust_i18n::t!("common.season", locale = "de", n = 2), "Staffel 2");
        assert_eq!(rust_i18n::t!("common.season", locale = "en", n = 2), "Season 2");
    }
}
