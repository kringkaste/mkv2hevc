//! Konfiguration: TOML-Datei unter ~/.config/mkv2hevc/config.toml.
//!
//! Im Dateiformat erben die Profile `interlaced` und `telecined` alle nicht
//! gesetzten Felder von `progressive`. Zur Laufzeit liegen immer drei
//! vollständig aufgelöste Profile vor.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::scan::ScanType;

/// Ein vollständiges Encoding-Profil. Fehlende Felder bekommen die Defaults.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub video_codec: String,
    pub crf: f32,
    pub preset: String,
    pub x265_params: String,
    /// Videofilter für `-vf`. `{parity}` wird durch `tff`/`bff` ersetzt.
    pub video_filter: String,
    pub extra_args: Vec<String>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            video_codec: "libx265".into(),
            crf: 20.0,
            preset: "slow".into(),
            x265_params: String::new(),
            video_filter: String::new(),
            extra_args: vec!["-pix_fmt".into(), "yuv420p".into()],
        }
    }
}

/// Profil im Dateiformat: alle Felder optional, fehlende erben von `progressive`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct ProfileOverride {
    #[serde(skip_serializing_if = "Option::is_none")]
    video_codec: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    crf: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    preset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    x265_params: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    video_filter: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extra_args: Option<Vec<String>>,
}

impl ProfileOverride {
    fn resolve(&self, base: &Profile) -> Profile {
        Profile {
            video_codec: self.video_codec.clone().unwrap_or_else(|| base.video_codec.clone()),
            crf: self.crf.unwrap_or(base.crf),
            preset: self.preset.clone().unwrap_or_else(|| base.preset.clone()),
            x265_params: self.x265_params.clone().unwrap_or_else(|| base.x265_params.clone()),
            video_filter: self.video_filter.clone().unwrap_or_else(|| base.video_filter.clone()),
            extra_args: self.extra_args.clone().unwrap_or_else(|| base.extra_args.clone()),
        }
    }

    /// Speichert nur die Felder, die vom Basisprofil abweichen.
    fn diff(p: &Profile, base: &Profile) -> Self {
        fn d<T: PartialEq + Clone>(a: &T, b: &T) -> Option<T> {
            (a != b).then(|| a.clone())
        }
        Self {
            video_codec: d(&p.video_codec, &base.video_codec),
            crf: d(&p.crf, &base.crf),
            preset: d(&p.preset, &base.preset),
            x265_params: d(&p.x265_params, &base.x265_params),
            video_filter: d(&p.video_filter, &base.video_filter),
            extra_args: d(&p.extra_args, &base.extra_args),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Analysis {
    /// Anzahl der idet-Stichproben, gleichmäßig über die Laufzeit verteilt.
    pub samples: u32,
    /// Frames pro Stichprobe.
    pub sample_frames: u32,
    /// Mindestanteil auswertbarer Frames, damit eine Stichprobe zählt.
    pub min_determined: f64,
    /// Anteil interlaced erkannter Frames, ab dem eine Quelle als interlaced gilt.
    pub interlace_threshold: f64,
    /// Anteil wiederholter Felder (bei ~29.97 fps), ab dem eine Quelle als telecined gilt.
    pub telecine_threshold: f64,
    /// Mindestanteil der dominanten Halbbildreihenfolge (TFF bzw. BFF), damit
    /// idet-Treffer als echtes Interlacing gelten.
    pub field_dominance: f64,
}

impl Default for Analysis {
    fn default() -> Self {
        Self {
            samples: 5,
            sample_frames: 400,
            min_determined: 0.3,
            interlace_threshold: 0.2,
            telecine_threshold: 0.25,
            field_dominance: 0.8,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Naming {
    /// Template im Serien-Modus.
    pub template: String,
    /// Template im Film-Modus.
    pub movie_template: String,
    /// Zeichen ersetzen, die unter Windows/SMB nicht erlaubt sind.
    pub windows_safe: bool,
}

impl Default for Naming {
    fn default() -> Self {
        Self {
            template: "{title} - S{season:02}E{index:02}".into(),
            movie_template: "{title}/{title}".into(),
            windows_safe: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notify {
    /// Shell-Befehl (per `sh -c`), der am Ende eines Auftrags läuft. Leer = aus.
    /// Daten kommen als Umgebungsvariablen `MKV2HEVC_*`.
    pub command: String,
    /// Den Befehl zusätzlich sofort ausführen, wenn eine Datei fehlschlägt.
    pub on_failure: bool,
    /// Terminal-Glocke bei Fehler und am Ende (tmux markiert das Fenster).
    pub bell: bool,
}

impl Default for Notify {
    fn default() -> Self {
        Self { command: String::new(), on_failure: true, bell: true }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tools {
    pub ffmpeg: String,
    pub ffprobe: String,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            ffmpeg: "ffmpeg".into(),
            ffprobe: "ffprobe".into(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Paths {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct ProfilesFile {
    progressive: Profile,
    interlaced: ProfileOverride,
    telecined: ProfileOverride,
}

impl Default for ProfilesFile {
    fn default() -> Self {
        Profiles::default().to_file()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct ConfigFile {
    tools: Tools,
    paths: Paths,
    analysis: Analysis,
    naming: Naming,
    notify: Notify,
    profiles: ProfilesFile,
}

/// Die drei aufgelösten Profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profiles {
    pub progressive: Profile,
    pub interlaced: Profile,
    pub telecined: Profile,
}

impl Default for Profiles {
    fn default() -> Self {
        let progressive = Profile::default();
        Self {
            interlaced: Profile {
                video_filter: "bwdif=mode=send_frame:parity={parity}:deint=all".into(),
                ..progressive.clone()
            },
            telecined: Profile {
                video_filter: "fieldmatch,decimate".into(),
                ..progressive.clone()
            },
            progressive,
        }
    }
}

impl Profiles {
    pub const NAMES: [&'static str; 3] = ["progressiv", "interlaced", "telecined"];

    pub fn for_scan(&self, scan: ScanType) -> &Profile {
        match scan {
            ScanType::Progressive => &self.progressive,
            ScanType::Interlaced(_) => &self.interlaced,
            ScanType::Telecined => &self.telecined,
        }
    }

    pub fn by_index(&self, i: usize) -> &Profile {
        match i {
            0 => &self.progressive,
            1 => &self.interlaced,
            _ => &self.telecined,
        }
    }

    pub fn by_index_mut(&mut self, i: usize) -> &mut Profile {
        match i {
            0 => &mut self.progressive,
            1 => &mut self.interlaced,
            _ => &mut self.telecined,
        }
    }

    fn to_file(&self) -> ProfilesFile {
        ProfilesFile {
            progressive: self.progressive.clone(),
            interlaced: ProfileOverride::diff(&self.interlaced, &self.progressive),
            telecined: ProfileOverride::diff(&self.telecined, &self.progressive),
        }
    }

    fn from_file(f: &ProfilesFile) -> Self {
        Self {
            progressive: f.progressive.clone(),
            interlaced: f.interlaced.resolve(&f.progressive),
            telecined: f.telecined.resolve(&f.progressive),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Config {
    pub tools: Tools,
    pub paths: Paths,
    pub analysis: Analysis,
    pub naming: Naming,
    pub notify: Notify,
    pub profiles: Profiles,
}

impl Config {
    pub fn from_toml(s: &str) -> Result<Self> {
        let f: ConfigFile = toml::from_str(s)?;
        Ok(Self {
            profiles: Profiles::from_file(&f.profiles),
            tools: f.tools,
            paths: f.paths,
            analysis: f.analysis,
            naming: f.naming,
            notify: f.notify,
        })
    }

    pub fn to_toml(&self) -> Result<String> {
        let f = ConfigFile {
            tools: self.tools.clone(),
            paths: self.paths.clone(),
            analysis: self.analysis.clone(),
            naming: self.naming.clone(),
            notify: self.notify.clone(),
            profiles: self.profiles.to_file(),
        };
        Ok(toml::to_string_pretty(&f)?)
    }

    /// Lädt die Config. Existiert sie nicht, wird sie mit Defaults angelegt.
    pub fn load_or_create(path: &Path) -> Result<Self> {
        if path.exists() {
            let s = std::fs::read_to_string(path)
                .with_context(|| format!("Config {} nicht lesbar", path.display()))?;
            Self::from_toml(&s).with_context(|| format!("Config {} fehlerhaft", path.display()))
        } else {
            let cfg = Self::default();
            cfg.save(path)?;
            Ok(cfg)
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, self.to_toml()?)
            .with_context(|| format!("Config {} nicht schreibbar", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inheritance_from_progressive() {
        let cfg = Config::from_toml(
            r#"
            [profiles.progressive]
            video_codec = "libx265"
            crf = 18
            preset = "medium"
            x265_params = "aq-mode=3"
            video_filter = ""
            extra_args = ["-pix_fmt", "yuv420p10le"]

            [profiles.interlaced]
            video_filter = "yadif"
            "#,
        )
        .unwrap();
        assert_eq!(cfg.profiles.interlaced.crf, 18.0);
        assert_eq!(cfg.profiles.interlaced.preset, "medium");
        assert_eq!(cfg.profiles.interlaced.video_filter, "yadif");
        assert_eq!(cfg.profiles.interlaced.extra_args.len(), 2);
        // telecined-Tabelle fehlt -> Default-Filter, Rest von progressive
        assert_eq!(cfg.profiles.telecined.video_filter, "fieldmatch,decimate");
        assert_eq!(cfg.profiles.telecined.crf, 18.0);
    }

    #[test]
    fn defaults_roundtrip() {
        let cfg = Config::default();
        let s = cfg.to_toml().unwrap();
        let back = Config::from_toml(&s).unwrap();
        assert_eq!(cfg, back);
        assert!(back.profiles.telecined.video_filter.contains("fieldmatch"));
    }

    #[test]
    fn example_config_matches_defaults() {
        let cfg = Config::from_toml(include_str!("../config.example.toml")).unwrap();
        assert_eq!(cfg, Config::default());
    }

    #[test]
    fn partial_progressive_profile() {
        let cfg = Config::from_toml("[profiles.progressive]\npreset = \"medium\"\n\n[notify]\ncommand = 'true'\n").unwrap();
        assert_eq!(cfg.profiles.progressive.preset, "medium");
        assert_eq!(cfg.profiles.progressive.crf, 20.0);
        // geerbt, Filter bleibt der Default des Profils
        assert_eq!(cfg.profiles.interlaced.preset, "medium");
        assert!(cfg.profiles.interlaced.video_filter.starts_with("bwdif"));
        assert_eq!(cfg.notify.command, "true");
        assert!(cfg.notify.on_failure && cfg.notify.bell);
    }

    #[test]
    fn empty_file_gives_defaults() {
        assert_eq!(Config::from_toml("").unwrap(), Config::default());
    }
}
