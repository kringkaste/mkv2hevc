//! Baut den ffmpeg-Aufruf und wertet `-progress pipe:1` aus.

use std::path::Path;

use crate::config::Profile;
use crate::scan::ScanType;

/// Argumente für ffmpeg (ohne Programmname).
pub fn build_args(profile: &Profile, scan: ScanType, src: &Path, out: &Path) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    let mut push = |s: &str| a.push(s.to_string());
    for s in ["-hide_banner", "-nostdin", "-y", "-loglevel", "info", "-nostats"] {
        push(s);
    }
    push("-i");
    a.push(src.to_string_lossy().into_owned());
    // Erste Videospur + alle Audio-/Untertitel-/Anhangspuren, Kapitel und Metadaten
    for s in [
        "-map", "0:v:0", "-map", "0:a?", "-map", "0:s?", "-map", "0:t?",
        "-map_chapters", "0", "-map_metadata", "0",
        "-c", "copy", "-c:v",
    ] {
        a.push(s.into());
    }
    a.push(profile.video_codec.clone());
    a.push("-crf".into());
    a.push(fmt_crf(profile.crf));
    if !profile.preset.trim().is_empty() {
        a.push("-preset".into());
        a.push(profile.preset.trim().into());
    }
    if !profile.x265_params.trim().is_empty() {
        a.push("-x265-params".into());
        a.push(profile.x265_params.trim().into());
    }
    let vf = profile.video_filter.trim().replace("{parity}", scan.parity());
    if !vf.is_empty() {
        a.push("-vf".into());
        a.push(vf);
    }
    a.extend(profile.extra_args.iter().cloned());
    for s in ["-max_muxing_queue_size", "4096", "-progress", "pipe:1", "-f", "matroska"] {
        a.push(s.into());
    }
    a.push(out.to_string_lossy().into_owned());
    a
}

fn fmt_crf(crf: f32) -> String {
    if crf.fract() == 0.0 {
        format!("{}", crf as i64)
    } else {
        format!("{crf}")
    }
}

/// Darstellung für Logs/Anzeige, mit einfachem Shell-Quoting.
pub fn shell_line(program: &str, args: &[String]) -> String {
    let q = |s: &str| {
        if s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=,+".contains(c)) {
            s.to_string()
        } else {
            format!("'{}'", s.replace('\'', r"'\''"))
        }
    };
    std::iter::once(program)
        .chain(args.iter().map(String::as_str))
        .map(q)
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Progress {
    /// Bisher encodierte Zeit in Sekunden.
    pub out_time: f64,
    /// Bisher encodierte Bilder.
    pub frame: u64,
    pub fps: f64,
    pub speed: f64,
    pub end: bool,
}

impl Progress {
    /// Korrigiert `out_time` und `speed` anhand der Bildanzahl.
    ///
    /// ffmpegs `out_time` kann an einer Spur mit sehr wenigen Paketen hängen
    /// bleiben (z.B. DVD-Untertitel mit nur einer Einblendung), während das
    /// Video normal weiterläuft. `out_fps` ist die Bildrate der Ausgabe.
    pub fn with_frame_time(mut self, out_fps: Option<f64>) -> Self {
        if let Some(out_fps) = out_fps.filter(|f| *f > 0.0) {
            let by_frames = self.frame as f64 / out_fps;
            if by_frames > self.out_time {
                self.out_time = by_frames;
                if self.fps > 0.0 {
                    self.speed = self.fps / out_fps;
                }
            }
        }
        self
    }
}

/// Liest die Bildrate des Ausgabevideos aus der ffmpeg-Ausgabe (stderr).
#[derive(Default)]
pub struct OutputFps {
    in_output: bool,
    found: bool,
}

impl OutputFps {
    pub fn feed(&mut self, line: &str) -> Option<f64> {
        if self.found {
            return None;
        }
        let line = line.trim();
        if line.starts_with("Output #0") {
            self.in_output = true;
        }
        if !self.in_output || !line.starts_with("Stream #0:") || !line.contains("Video:") {
            return None;
        }
        let fps = line.split(',').find_map(|p| p.trim().strip_suffix(" fps")?.trim().parse::<f64>().ok())?;
        self.found = true;
        Some(fps)
    }
}

/// Sammelt `key=value`-Zeilen und liefert pro Block ein [`Progress`].
#[derive(Default)]
pub struct ProgressParser {
    cur: Progress,
}

impl ProgressParser {
    pub fn feed(&mut self, line: &str) -> Option<Progress> {
        let (k, v) = line.trim().split_once('=')?;
        let v = v.trim();
        match k {
            // out_time_us ist korrekt in µs (out_time_ms trotz des Namens ebenfalls)
            "out_time_us" => {
                if let Ok(us) = v.parse::<i64>() {
                    self.cur.out_time = us.max(0) as f64 / 1_000_000.0;
                }
            }
            "frame" => self.cur.frame = v.parse().unwrap_or(self.cur.frame),
            "fps" => self.cur.fps = v.parse().unwrap_or(self.cur.fps),
            "speed" => {
                self.cur.speed = v.trim_end_matches('x').trim().parse().unwrap_or(self.cur.speed)
            }
            "progress" => {
                self.cur.end = v == "end";
                return Some(self.cur);
            }
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::FieldOrder;
    use std::path::PathBuf;

    #[test]
    fn args_for_interlaced() {
        let p = Profile {
            crf: 19.5,
            x265_params: "aq-mode=3".into(),
            video_filter: "bwdif=parity={parity}".into(),
            extra_args: vec!["-pix_fmt".into(), "yuv420p10le".into()],
            ..Profile::default()
        };
        let a = build_args(
            &p,
            ScanType::Interlaced(FieldOrder::Bff),
            &PathBuf::from("/in/a b.mkv"),
            &PathBuf::from("/out/x.mkv.part"),
        );
        let s = a.join(" ");
        assert!(s.contains("-c copy -c:v libx265 -crf 19.5 -preset slow"));
        assert!(s.contains("-x265-params aq-mode=3"));
        assert!(s.contains("-vf bwdif=parity=bff"));
        assert!(s.contains("-pix_fmt yuv420p10le"));
        assert!(s.ends_with("-f matroska /out/x.mkv.part"));
        assert!(a.contains(&"/in/a b.mkv".to_string()));
    }

    #[test]
    fn args_without_filter() {
        let a = build_args(&Profile::default(), ScanType::Progressive, Path::new("i.mkv"), Path::new("o"));
        assert!(!a.contains(&"-vf".to_string()));
        assert!(!a.contains(&"-x265-params".to_string()));
        assert!(a.join(" ").contains("-crf 20 "));
        assert!(a.join(" ").contains("-pix_fmt yuv420p "));
    }

    #[test]
    fn progress_blocks() {
        let mut p = ProgressParser::default();
        let input = "frame= 100\nfps=87.5\nout_time_us=4000000\nout_time=00:00:04.000000\nspeed=3.5x\nprogress=continue\n\
                     fps=90\nout_time_us=8000000\nspeed=N/A\nprogress=end\n";
        let out: Vec<Progress> = input.lines().filter_map(|l| p.feed(l)).collect();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].out_time, 4.0);
        assert_eq!(out[0].frame, 100);
        assert_eq!(out[0].fps, 87.5);
        assert_eq!(out[0].speed, 3.5);
        assert!(!out[0].end);
        assert_eq!(out[1].out_time, 8.0);
        assert_eq!(out[1].speed, 3.5); // N/A behält den alten Wert
        assert!(out[1].end);
    }

    #[test]
    fn stuck_out_time_uses_frames() {
        // Werte aus einem echten Lauf: Untertitelspur mit nur einem Paket
        let p = Progress { out_time: 64.23, frame: 35676, fps: 24.0, speed: 0.0426, end: true };
        let c = p.with_frame_time(Some(25.0));
        assert!((c.out_time - 1427.04).abs() < 0.001);
        assert!((c.speed - 0.96).abs() < 0.001);
        assert_eq!(p.with_frame_time(None), p);
        // out_time weiter als die Bildanzahl: unverändert
        let ok = Progress { out_time: 10.0, frame: 240, fps: 48.0, speed: 2.0, end: false };
        assert_eq!(ok.with_frame_time(Some(25.0)), ok);
    }

    #[test]
    fn output_fps_ignores_input() {
        let mut o = OutputFps::default();
        let lines = [
            "Input #0, matroska,webm, from 'a.mkv':",
            "  Stream #0:0(eng): Video: mpeg2video (Main), yuv420p(tv, top first), 720x480, 29.97 fps, 29.97 tbr, 1k tbn",
            "Output #0, matroska, to 'b.mkv.part':",
            "  Stream #0:0(eng): Video: hevc, yuv420p(tv, progressive), 720x480 [SAR 8:9 DAR 4:3], q=2-31, 23.98 fps, 1k tbn",
        ];
        assert_eq!(lines.iter().filter_map(|l| o.feed(l)).collect::<Vec<_>>(), vec![23.98]);
    }

    #[test]
    fn quoting() {
        assert_eq!(shell_line("ffmpeg", &["-i".into(), "a b's.mkv".into()]), r"ffmpeg -i 'a b'\''s.mkv'");
    }
}
