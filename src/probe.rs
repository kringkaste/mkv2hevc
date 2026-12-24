//! ffprobe-Aufruf und Auswertung der JSON-Ausgabe.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use tokio::process::Command;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProbeInfo {
    pub duration: Option<f64>,
    pub video: Option<VideoInfo>,
    pub audio: Vec<StreamInfo>,
    pub subtitles: Vec<StreamInfo>,
    pub chapters: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VideoInfo {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub field_order: Option<String>,
    pub frame_rate: String,
    pub dar: Option<String>,
}

impl VideoInfo {
    /// Bildrate als Zahl (aus "30000/1001").
    pub fn fps(&self) -> Option<f64> {
        let (n, d) = self.frame_rate.split_once('/')?;
        let (n, d): (f64, f64) = (n.parse().ok()?, d.parse().ok()?);
        (d > 0.0).then(|| n / d)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StreamInfo {
    pub index: u32,
    pub codec: String,
    pub language: Option<String>,
    pub channels: Option<u32>,
}

impl StreamInfo {
    pub fn short(&self) -> String {
        let lang = self.language.as_deref().unwrap_or("und");
        match self.channels {
            Some(c) => format!("{lang} {} {c}ch", self.codec),
            None => format!("{lang} {}", self.codec),
        }
    }
}

// --- Rohformat von ffprobe ---

#[derive(Deserialize)]
struct RawOutput {
    #[serde(default)]
    streams: Vec<RawStream>,
    #[serde(default)]
    format: Option<RawFormat>,
    #[serde(default)]
    chapters: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct RawFormat {
    duration: Option<String>,
}

#[derive(Deserialize)]
struct RawStream {
    index: u32,
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    field_order: Option<String>,
    avg_frame_rate: Option<String>,
    r_frame_rate: Option<String>,
    display_aspect_ratio: Option<String>,
    channels: Option<u32>,
    #[serde(default)]
    tags: std::collections::HashMap<String, String>,
}

pub fn parse_json(json: &str) -> Result<ProbeInfo> {
    let raw: RawOutput = serde_json::from_str(json).context("ffprobe-JSON nicht lesbar")?;
    let mut info = ProbeInfo {
        duration: raw
            .format
            .and_then(|f| f.duration)
            .and_then(|d| d.parse().ok()),
        chapters: raw.chapters.len(),
        ..Default::default()
    };
    for s in raw.streams {
        let codec = s.codec_name.clone().unwrap_or_else(|| "?".into());
        let language = s.tags.get("language").cloned();
        match s.codec_type.as_deref() {
            Some("video") if info.video.is_none() => {
                // MakeMKV-avg_frame_rate ist manchmal 0/0 -> r_frame_rate nehmen
                let rate = s
                    .avg_frame_rate
                    .filter(|r| r != "0/0")
                    .or(s.r_frame_rate)
                    .unwrap_or_default();
                info.video = Some(VideoInfo {
                    codec,
                    width: s.width.unwrap_or(0),
                    height: s.height.unwrap_or(0),
                    field_order: s.field_order,
                    frame_rate: rate,
                    dar: s.display_aspect_ratio,
                });
            }
            Some("audio") => info.audio.push(StreamInfo {
                index: s.index,
                codec,
                language,
                channels: s.channels,
            }),
            Some("subtitle") => info.subtitles.push(StreamInfo {
                index: s.index,
                codec,
                language,
                channels: None,
            }),
            _ => {}
        }
    }
    Ok(info)
}

pub async fn probe(ffprobe: &str, path: &Path) -> Result<ProbeInfo> {
    let out = Command::new(ffprobe)
        .args(["-v", "error", "-print_format", "json"])
        .args(["-show_format", "-show_streams", "-show_chapters"])
        .arg(path)
        .kill_on_drop(true)
        .output()
        .await
        .with_context(|| format!("{ffprobe} konnte nicht gestartet werden"))?;
    if !out.status.success() {
        bail!(
            "ffprobe fehlgeschlagen: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let info = parse_json(&String::from_utf8_lossy(&out.stdout))?;
    if info.video.is_none() {
        bail!("keine Videospur gefunden");
    }
    Ok(info)
}

pub fn fmt_duration(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_makemkv_like_output() {
        let json = r#"{
          "streams": [
            {"index":0,"codec_name":"mpeg2video","codec_type":"video","width":720,"height":576,
             "field_order":"tt","r_frame_rate":"25/1","avg_frame_rate":"0/0","display_aspect_ratio":"16:9"},
            {"index":1,"codec_name":"ac3","codec_type":"audio","channels":6,"tags":{"language":"ger"}},
            {"index":2,"codec_name":"ac3","codec_type":"audio","channels":2,"tags":{"language":"eng"}},
            {"index":3,"codec_name":"dvd_subtitle","codec_type":"subtitle","tags":{"language":"ger"}}
          ],
          "chapters": [{"id":0},{"id":1}],
          "format": {"duration":"2654.120000"}
        }"#;
        let p = parse_json(json).unwrap();
        let v = p.video.unwrap();
        assert_eq!(v.frame_rate, "25/1");
        assert_eq!(v.field_order.as_deref(), Some("tt"));
        assert_eq!(p.audio.len(), 2);
        assert_eq!(p.subtitles.len(), 1);
        assert_eq!(p.chapters, 2);
        assert!((p.duration.unwrap() - 2654.12).abs() < 1e-6);
        assert_eq!(p.audio[0].short(), "ger ac3 6ch");
    }

    #[test]
    fn fps_parsing() {
        let v = VideoInfo {
            frame_rate: "30000/1001".into(),
            ..Default::default()
        };
        assert!((v.fps().unwrap() - 29.97).abs() < 0.01);
    }
}
