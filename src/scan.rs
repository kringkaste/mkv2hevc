//! Erkennt den Scan-Typ (progressiv / interlaced / telecined) über ffprobe
//! `field_order` und eine Stichprobe mit dem ffmpeg-Filter `idet`.

use std::fmt;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::config::Analysis;
use crate::probe::ProbeInfo;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FieldOrder {
    Tff,
    Bff,
}

impl FieldOrder {
    pub fn parity(self) -> &'static str {
        match self {
            FieldOrder::Tff => "tff",
            FieldOrder::Bff => "bff",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScanType {
    Progressive,
    Interlaced(FieldOrder),
    Telecined,
}

impl ScanType {
    /// Reihenfolge, in der man in der TUI per Override durchschaltet.
    pub const ALL: [ScanType; 4] = [
        ScanType::Progressive,
        ScanType::Interlaced(FieldOrder::Tff),
        ScanType::Interlaced(FieldOrder::Bff),
        ScanType::Telecined,
    ];

    pub fn parity(self) -> &'static str {
        match self {
            ScanType::Interlaced(fo) => fo.parity(),
            _ => "auto",
        }
    }
}

impl fmt::Display for ScanType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScanType::Progressive => write!(f, "progressiv"),
            ScanType::Interlaced(FieldOrder::Tff) => write!(f, "interlaced TFF"),
            ScanType::Interlaced(FieldOrder::Bff) => write!(f, "interlaced BFF"),
            ScanType::Telecined => write!(f, "telecined"),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdetStats {
    pub tff: u64,
    pub bff: u64,
    pub progressive: u64,
    pub undetermined: u64,
    pub rep_neither: u64,
    pub rep_top: u64,
    pub rep_bottom: u64,
}

impl IdetStats {
    pub fn interlaced_ratio(&self) -> f64 {
        let det = self.tff + self.bff + self.progressive;
        if det == 0 {
            0.0
        } else {
            (self.tff + self.bff) as f64 / det as f64
        }
    }

    /// Anteil der Frames, die idet überhaupt zuordnen konnte.
    pub fn determined_ratio(&self) -> f64 {
        let det = self.tff + self.bff + self.progressive;
        if det == 0 { 0.0 } else { det as f64 / (det + self.undetermined) as f64 }
    }

    pub fn repeated_ratio(&self) -> f64 {
        let all = self.rep_neither + self.rep_top + self.rep_bottom;
        if all == 0 {
            0.0
        } else {
            (self.rep_top + self.rep_bottom) as f64 / all as f64
        }
    }
}

impl std::iter::Sum for IdetStats {
    fn sum<I: Iterator<Item = Self>>(iter: I) -> Self {
        iter.fold(Self::default(), |a, b| Self {
            tff: a.tff + b.tff,
            bff: a.bff + b.bff,
            progressive: a.progressive + b.progressive,
            undetermined: a.undetermined + b.undetermined,
            rep_neither: a.rep_neither + b.rep_neither,
            rep_top: a.rep_top + b.rep_top,
            rep_bottom: a.rep_bottom + b.rep_bottom,
        })
    }
}

/// Wert hinter `label` (z.B. "TFF:") in `line` lesen.
fn value_after(line: &str, label: &str) -> Option<u64> {
    let rest = &line[line.find(label)? + label.len()..];
    rest.split_whitespace().next()?.parse().ok()
}

/// Wertet die stderr-Ausgabe von `-vf idet` aus. Maßgeblich sind die letzten
/// Zeilen "Multi frame detection" und "Repeated Fields".
pub fn parse_idet(stderr: &str) -> Option<IdetStats> {
    let multi = stderr
        .lines()
        .rev()
        .find(|l| l.contains("Multi frame detection:"))?;
    let mut s = IdetStats {
        tff: value_after(multi, "TFF:")?,
        bff: value_after(multi, "BFF:")?,
        progressive: value_after(multi, "Progressive:")?,
        undetermined: value_after(multi, "Undetermined:")?,
        ..Default::default()
    };
    if let Some(rep) = stderr
        .lines()
        .rev()
        .find(|l| l.contains("Repeated Fields:"))
    {
        s.rep_neither = value_after(rep, "Neither:").unwrap_or(0);
        s.rep_top = value_after(rep, "Top:").unwrap_or(0);
        s.rep_bottom = value_after(rep, "Bottom:").unwrap_or(0);
    }
    Some(s)
}

fn is_ntsc_rate(fps: Option<f64>) -> bool {
    fps.is_some_and(|f| (f - 30000.0 / 1001.0).abs() < 0.05)
}

/// Hinweis aus ffprobe `field_order`.
pub fn from_field_order(fo: Option<&str>) -> Option<ScanType> {
    match fo? {
        "progressive" => Some(ScanType::Progressive),
        "tt" | "tb" => Some(ScanType::Interlaced(FieldOrder::Tff)),
        "bb" | "bt" => Some(ScanType::Interlaced(FieldOrder::Bff)),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Classification {
    pub scan: ScanType,
    /// Ergebnis nicht eindeutig – in der TUI prüfen.
    pub uncertain: bool,
}

/// Klassifiziert anhand der idet-Statistik. `fps` dient zur Telecine-Plausibilisierung.
pub fn classify(stats: &IdetStats, fps: Option<f64>, cfg: &Analysis) -> Classification {
    let sure = |scan| Classification { scan, uncertain: false };
    // Hard-Telecine (3:2-Pulldown) wiederholt 2 von 5 Feldern, das gibt es nur bei NTSC-Material.
    if is_ntsc_rate(fps) && stats.repeated_ratio() > cfg.telecine_threshold {
        return sure(ScanType::Telecined);
    }
    if stats.interlaced_ratio() <= cfg.interlace_threshold {
        return sure(ScanType::Progressive);
    }
    // Echtes Interlacing hat eine klar dominante Halbbildreihenfolge. Verteilen sich
    // die Treffer gleichmäßig auf TFF/BFF, sind es meist Fehlalarme bei progressivem
    // Material mit feinen Details/schneller Bewegung.
    let (tff, bff) = (stats.tff as f64, stats.bff as f64);
    let dominance = tff.max(bff) / (tff + bff);
    if dominance >= cfg.field_dominance {
        let order = if stats.tff >= stats.bff { FieldOrder::Tff } else { FieldOrder::Bff };
        return sure(ScanType::Interlaced(order));
    }
    Classification {
        // field_order hilft hier nicht: progressive PAL-DVDs sind oft als "tt" markiert.
        scan: ScanType::Progressive,
        uncertain: true,
    }
}

/// Eine idet-Stichprobe an einer Stelle des Videos.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    /// Position als Anteil der Dauer.
    pub position: f64,
    pub stats: IdetStats,
    /// Typ dieser Stelle, `None` bei zu wenigen auswertbaren Frames.
    pub scan: Option<ScanType>,
}

/// Interlaced-Treffer, die vermutlich Fehlalarme sind: Die Halbbildreihenfolge
/// widerspricht field_order, und weniger als die Hälfte der Frames ist betroffen.
fn is_false_alarm(s: &Sample, hint: Option<ScanType>) -> bool {
    matches!((s.scan, hint), (Some(ScanType::Interlaced(a)), Some(ScanType::Interlaced(b))) if a != b)
        && s.stats.interlaced_ratio() < 0.5
}

/// Fasst mehrere Stichproben zu einem Ergebnis zusammen. `hint` ist der Typ laut field_order.
pub fn combine(samples: &[(f64, IdetStats)], fps: Option<f64>, hint: Option<ScanType>, cfg: &Analysis) -> Detection {
    let samples: Vec<Sample> = samples
        .iter()
        .map(|&(position, stats)| Sample {
            position,
            stats,
            scan: (stats.determined_ratio() >= cfg.min_determined).then(|| classify(&stats, fps, cfg).scan),
        })
        .collect();
    let types: Vec<ScanType> = samples.iter().filter_map(|s| s.scan).collect();
    // Nicht auswertbare Stellen zählen nur mit, wenn es keine anderen gibt
    let stats: IdetStats =
        samples.iter().filter(|s| types.is_empty() || s.scan.is_some()).map(|s| s.stats).sum();
    let c = classify(&stats, fps, cfg);

    let mut reasons = Vec::new();
    if types.len() * 2 < samples.len() || types.is_empty() {
        reasons.push(format!("nur {} von {} Stichproben auswertbar", types.len(), samples.len()));
    }
    let deviating: Vec<&Sample> = samples.iter().filter(|s| s.scan.is_some_and(|t| t != c.scan)).collect();
    let differing = deviating.len();
    // Eine einzelne, in sich widersprüchliche Stelle macht das Ergebnis nicht unsicher
    let false_alarm = match deviating[..] {
        [s] if c.scan == ScanType::Progressive && types.len() >= 3 && is_false_alarm(s, hint) => Some(s.position),
        _ => None,
    };
    if differing > 0 && false_alarm.is_none() {
        reasons.push(format!("{differing} von {} Stichproben weichen ab (gemischtes Material?)", types.len()));
    }
    if c.uncertain {
        reasons.push("keine eindeutige Halbbildreihenfolge".into());
    }
    let mut note = format!(
        "idet: {:.0}% interlaced, {:.0}% wiederholte Felder",
        stats.interlaced_ratio() * 100.0,
        stats.repeated_ratio() * 100.0
    );
    if let Some(pos) = false_alarm {
        note.push_str(&format!(
            " – Treffer bei {:.0}% vermutlich Fehlalarm (Halbbildreihenfolge passt nicht zu field_order)",
            pos * 100.0
        ));
    }
    if !reasons.is_empty() {
        note.push_str(&format!(" – unsicher: {}; bitte prüfen", reasons.join(", ")));
    }
    Detection { detected: c.scan, uncertain: !reasons.is_empty(), idet: Some(stats), samples, note }
}

/// Typ, den mehr als die Hälfte von mindestens drei Dateien hat.
pub fn majority(types: &[ScanType]) -> Option<ScanType> {
    if types.len() < 3 {
        return None;
    }
    ScanType::ALL.into_iter().find(|t| types.iter().filter(|x| *x == t).count() * 2 > types.len())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Detection {
    pub detected: ScanType,
    pub uncertain: bool,
    /// Summe der ausgewerteten Stichproben.
    pub idet: Option<IdetStats>,
    pub samples: Vec<Sample>,
    /// Kurzbegründung für die Anzeige.
    pub note: String,
}

/// Startpositionen (Anteil der Dauer) und Frames pro Stichprobe. Bei kurzen
/// Dateien oder unbekannter Dauer eine zusammenhängende Stichprobe ab Anfang.
pub fn sample_plan(duration: Option<f64>, fps: Option<f64>, cfg: &Analysis) -> (Vec<f64>, u32) {
    let n = cfg.samples.max(1);
    let frames = cfg.sample_frames.max(1);
    let total = duration.unwrap_or(0.0) * fps.filter(|f| *f > 0.0).unwrap_or(25.0);
    // Abstand zweier Stichproben muss mindestens doppelt so lang sein wie eine Stichprobe
    if total < 2.0 * f64::from(n) * f64::from(frames) {
        return (vec![0.0], n.saturating_mul(frames));
    }
    ((0..n).map(|i| (f64::from(i) + 0.5) / f64::from(n)).collect(), frames)
}

/// ffmpeg mit idet über eine Stichprobe ab `start` Sekunden laufen lassen.
pub async fn run_idet(ffmpeg: &str, path: &Path, start: f64, frames: u32) -> Result<IdetStats> {
    let out = Command::new(ffmpeg)
        .args(["-hide_banner", "-nostdin", "-nostats", "-loglevel", "info"])
        .args(["-ss", &format!("{start:.3}")])
        .arg("-i")
        .arg(path)
        .args(["-map", "0:v:0", "-an", "-sn", "-dn"])
        .args(["-frames:v", &frames.to_string()])
        .args(["-vf", "idet", "-f", "null", "-"])
        .kill_on_drop(true)
        .output()
        .await
        .with_context(|| format!("{ffmpeg} konnte nicht gestartet werden"))?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    parse_idet(&stderr).with_context(|| {
        let tail: Vec<&str> = stderr.lines().rev().take(3).collect();
        format!("idet lieferte kein Ergebnis: {}", tail.join(" | "))
    })
}

/// Vollständige Erkennung: idet-Stichproben, Fallback auf field_order.
pub async fn detect(ffmpeg: &str, path: &Path, probe: &ProbeInfo, cfg: &Analysis) -> Detection {
    let video = probe.video.as_ref();
    let fps = video.and_then(|v| v.fps());
    let hint = from_field_order(video.and_then(|v| v.field_order.as_deref()));
    let (positions, frames) = sample_plan(probe.duration, fps, cfg);
    let mut samples = Vec::new();
    let mut error = None;
    for pos in positions {
        match run_idet(ffmpeg, path, probe.duration.unwrap_or(0.0) * pos, frames).await {
            Ok(stats) => samples.push((pos, stats)),
            Err(e) => error = Some(e),
        }
    }
    match error {
        Some(e) if samples.is_empty() => Detection {
            detected: hint.unwrap_or(ScanType::Progressive),
            uncertain: true,
            idet: None,
            samples: Vec::new(),
            note: format!("Fallback field_order – {e:#}"),
        },
        error => {
            let mut d = combine(&samples, fps, hint, cfg);
            if let Some(e) = error {
                d.uncertain = true;
                d.note.push_str(&format!(" – Stichprobe fehlgeschlagen: {e:#}"));
            }
            d
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDET_INTERLACED: &str = "\
[Parsed_idet_0 @ 0x5581] Repeated Fields: Neither:   999 Top:     0 Bottom:     1
[Parsed_idet_0 @ 0x5581] Single frame detection: TFF:   801 BFF:     0 Progressive:   120 Undetermined:    79
[Parsed_idet_0 @ 0x5581] Multi frame detection: TFF:   950 BFF:     0 Progressive:    40 Undetermined:    10
";

    const IDET_TELECINE: &str = "\
[Parsed_idet_0 @ 0x1] Repeated Fields: Neither:   600 Top:   200 Bottom:   200
[Parsed_idet_0 @ 0x1] Single frame detection: TFF:   300 BFF:     0 Progressive:   650 Undetermined:    50
[Parsed_idet_0 @ 0x1] Multi frame detection: TFF:   400 BFF:     0 Progressive:   600 Undetermined:     0
";

    const IDET_PROGRESSIVE: &str = "\
[Parsed_idet_0 @ 0x1] Repeated Fields: Neither:  1000 Top:     0 Bottom:     0
[Parsed_idet_0 @ 0x1] Single frame detection: TFF:     3 BFF:     1 Progressive:   900 Undetermined:    96
[Parsed_idet_0 @ 0x1] Multi frame detection: TFF:     0 BFF:     0 Progressive:   998 Undetermined:     2
";

    #[test]
    fn parse_values() {
        let s = parse_idet(IDET_INTERLACED).unwrap();
        assert_eq!(s.tff, 950);
        assert_eq!(s.progressive, 40);
        assert_eq!(s.undetermined, 10);
        assert_eq!(s.rep_neither, 999);
        assert_eq!(s.rep_bottom, 1);
        assert!(parse_idet("garbage").is_none());
    }

    #[test]
    fn classification() {
        let cfg = Analysis::default();
        let pal = Some(25.0);
        let ntsc = Some(30000.0 / 1001.0);
        let c = |s: &str, fps| classify(&parse_idet(s).unwrap(), fps, &cfg).scan;
        assert_eq!(c(IDET_INTERLACED, pal), ScanType::Interlaced(FieldOrder::Tff));
        assert_eq!(c(IDET_PROGRESSIVE, pal), ScanType::Progressive);
        assert_eq!(c(IDET_TELECINE, ntsc), ScanType::Telecined);
        // gleiches Muster bei PAL ist kein Telecine, sondern interlaced
        assert_eq!(c(IDET_TELECINE, pal), ScanType::Interlaced(FieldOrder::Tff));
    }

    #[test]
    fn ambiguous_field_order_is_uncertain() {
        // progressives Testbild mit schneller Bewegung: Fehltreffer gleichmäßig auf TFF/BFF
        let s = IdetStats { tff: 186, bff: 186, progressive: 128, rep_neither: 500, ..Default::default() };
        let cfg = Analysis::default();
        let c = classify(&s, Some(25.0), &cfg);
        assert_eq!(c, Classification { scan: ScanType::Progressive, uncertain: true });
    }

    #[test]
    fn combining_samples() {
        let cfg = Analysis::default();
        let prog = IdetStats { progressive: 390, undetermined: 10, rep_neither: 400, ..Default::default() };
        let tff = IdetStats { tff: 380, progressive: 10, undetermined: 10, rep_neither: 400, ..Default::default() };
        // dunkle Szene: kaum auswertbar, die wenigen Treffer sind Fehlalarme
        let dark = IdetStats { tff: 9, progressive: 3, undetermined: 388, rep_neither: 400, ..Default::default() };
        let run = |v: &[IdetStats]| {
            let v: Vec<_> = v.iter().map(|s| (0.5, *s)).collect();
            combine(&v, Some(25.0), None, &cfg)
        };
        let i_tff = ScanType::Interlaced(FieldOrder::Tff);
        let check = |v: &[IdetStats], scan, uncertain| {
            let d = run(v);
            assert_eq!((d.detected, d.uncertain), (scan, uncertain), "{}", d.note);
        };
        check(&[prog; 5], ScanType::Progressive, false);
        check(&[tff; 5], i_tff, false);
        check(&[prog, prog, dark, prog, prog], ScanType::Progressive, false);
        check(&[dark; 5], i_tff, true);
        check(&[prog, dark, dark, dark, prog], ScanType::Progressive, true);
        check(&[prog, tff, tff, prog, prog], i_tff, true);
        check(&[prog, IdetStats::default()], ScanType::Progressive, false);
    }

    #[test]
    fn contradicting_field_order_is_false_alarm() {
        // Summen aus einer echten Folge (Film von 1974, PAL, field_order tt): 21 TFF, 160 BFF
        let cfg = Analysis::default();
        let prog = IdetStats { progressive: 400, undetermined: 1, ..Default::default() };
        let bff = IdetStats { tff: 21, bff: 160, progressive: 218, undetermined: 2, ..Default::default() };
        let full = IdetStats { bff: 400, undetermined: 1, ..Default::default() };
        let tff = ScanType::Interlaced(FieldOrder::Tff);
        let run = |v: &[IdetStats], hint| {
            let v: Vec<_> = v.iter().map(|s| (0.9, *s)).collect();
            let d = combine(&v, Some(25.0), hint, &cfg);
            assert_eq!(d.detected, ScanType::Progressive, "{}", d.note);
            (d.uncertain, d.note.contains("Fehlalarm"))
        };
        assert_eq!(run(&[prog, prog, prog, prog, bff], Some(tff)), (false, true));
        // passende oder fehlende Markierung: bleibt unsicher
        assert_eq!(run(&[prog, prog, prog, prog, bff], Some(ScanType::Interlaced(FieldOrder::Bff))), (true, false));
        assert_eq!(run(&[prog, prog, prog, prog, bff], None), (true, false));
        // zwei Stellen oder eine durchgehend betroffene: bleibt unsicher
        assert_eq!(run(&[prog, prog, prog, bff, bff], Some(tff)), (true, false));
        assert_eq!(run(&[prog, prog, prog, prog, full], Some(tff)), (true, false));
    }

    #[test]
    fn sample_positions() {
        let cfg = Analysis::default();
        let (pos, frames) = sample_plan(Some(1427.0), Some(25.0), &cfg);
        assert_eq!(frames, 400);
        assert_eq!(pos.len(), 5);
        assert!((pos[0] - 0.1).abs() < 1e-9 && (pos[4] - 0.9).abs() < 1e-9);
        assert_eq!(sample_plan(Some(20.0), Some(25.0), &cfg), (vec![0.0], 2000));
        assert_eq!(sample_plan(None, None, &cfg), (vec![0.0], 2000));
    }

    #[test]
    fn majority_type() {
        let (p, i) = (ScanType::Progressive, ScanType::Interlaced(FieldOrder::Tff));
        assert_eq!(majority(&[p, p, i, p]), Some(p));
        assert_eq!(majority(&[p, i]), None);
        assert_eq!(majority(&[p, p, i, i]), None);
    }

    #[test]
    fn field_order_hint() {
        assert_eq!(from_field_order(Some("bb")), Some(ScanType::Interlaced(FieldOrder::Bff)));
        assert_eq!(from_field_order(Some("progressive")), Some(ScanType::Progressive));
        assert_eq!(from_field_order(Some("unknown")), None);
        assert_eq!(from_field_order(None), None);
    }
}
