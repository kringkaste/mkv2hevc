//! Benachrichtigungen über einen frei konfigurierbaren Shell-Befehl.
//!
//! Der Befehl aus `[notify] command` wird per `sh -c` ausgeführt und bekommt
//! die Daten als Umgebungsvariablen `MKV2HEVC_*` (siehe [`Notification::env`]).

use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

use crate::config::Notify;
use crate::job::{ItemStatus, Job};
use crate::probe::fmt_duration;

/// Maximale Laufzeit des Benachrichtigungsbefehls.
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    /// `finished` oder `item_failed`
    pub event: &'static str,
    /// `ok`, `errors` oder `failed`
    pub status: &'static str,
    /// Kurzer Betreff, garantiert ASCII (für Mail-/HTTP-Header).
    pub title: String,
    /// Eine Zeile.
    pub summary: String,
    /// Mehrzeiliger Text inkl. Zusammenfassung.
    pub body: String,
    extra: Vec<(&'static str, String)>,
}

fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_else(|| "localhost".into())
}

fn ascii(s: String) -> String {
    s.chars().map(|c| if c.is_ascii() && !c.is_ascii_control() { c } else { '?' }).collect()
}

fn name(p: &std::path::Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

fn counts(job: &Job) -> (usize, usize, usize) {
    let c = |s: ItemStatus| job.items.iter().filter(|i| i.status == s).count();
    (c(ItemStatus::Done), c(ItemStatus::Failed), c(ItemStatus::Skipped))
}

fn common(job: &Job) -> Vec<(&'static str, String)> {
    let (done, failed, skipped) = counts(job);
    vec![
        ("MKV2HEVC_HOST", hostname()),
        ("MKV2HEVC_JOB_ID", job.id.clone()),
        ("MKV2HEVC_TARGET_DIR", job.target_dir.display().to_string()),
        ("MKV2HEVC_TOTAL", job.items.len().to_string()),
        ("MKV2HEVC_DONE", done.to_string()),
        ("MKV2HEVC_FAILED", failed.to_string()),
        ("MKV2HEVC_SKIPPED", skipped.to_string()),
    ]
}

impl Notification {
    /// Zusammenfassung am Ende eines Auftrags.
    pub fn finished(job: &Job, elapsed: Duration) -> Self {
        let (done, failed, skipped) = counts(job);
        let host = hostname();
        let runtime = fmt_duration(elapsed.as_secs_f64());
        let summary = format!(
            "Auftrag {} auf {host}: {done} fertig, {failed} Fehler, {skipped} übersprungen (Laufzeit {runtime})",
            job.id
        );
        let mut body = format!("{summary}\nZiel: {}\n", job.target_dir.display());
        for (status, heading) in [(ItemStatus::Failed, "Fehlgeschlagen"), (ItemStatus::Skipped, "Übersprungen")] {
            let items: Vec<_> = job.items.iter().filter(|i| i.status == status).collect();
            if items.is_empty() {
                continue;
            }
            body.push_str(&format!("\n{heading}:\n"));
            for i in items {
                body.push_str(&format!("- {}: {}\n", name(&i.src), i.message.as_deref().unwrap_or("")));
            }
        }
        let title = if failed > 0 {
            format!("mkv2hevc@{host}: Auftrag mit {failed} Fehler(n) beendet")
        } else {
            format!("mkv2hevc@{host}: Auftrag fertig ({done} Dateien)")
        };
        let mut extra = common(job);
        extra.push(("MKV2HEVC_RUNTIME", runtime));
        Self {
            event: "finished",
            status: if failed > 0 { "errors" } else { "ok" },
            title: ascii(title),
            summary,
            body,
            extra,
        }
    }

    /// Sofortmeldung, wenn eine einzelne Datei fehlschlägt.
    pub fn item_failed(job: &Job, idx: usize) -> Self {
        let item = &job.items[idx];
        let host = hostname();
        let pos = format!("{}/{}", idx + 1, job.items.len());
        let message = item.message.clone().unwrap_or_default();
        let summary = format!("Fehler bei {} (Datei {pos}, Auftrag {} auf {host}): {message}", name(&item.src), job.id);
        let log = item.log.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        let remaining = job.items[idx + 1..].iter().filter(|i| i.status == ItemStatus::Pending).count();
        let body = format!(
            "{summary}\nQuelle: {}\nZiel: {}\nLog: {log}\n\n{}\n",
            item.src.display(),
            item.dest.display(),
            if remaining > 0 {
                format!("Der Batch läuft weiter, noch {remaining} Datei(en) offen.")
            } else {
                "Das war die letzte Datei des Auftrags.".to_string()
            }
        );
        let mut extra = common(job);
        extra.extend([
            ("MKV2HEVC_FILE", item.src.display().to_string()),
            ("MKV2HEVC_DEST", item.dest.display().to_string()),
            ("MKV2HEVC_MESSAGE", message),
            ("MKV2HEVC_LOG", log),
        ]);
        Self {
            event: "item_failed",
            status: "failed",
            title: ascii(format!("mkv2hevc@{host}: Fehler bei Datei {pos}")),
            summary,
            body,
            extra,
        }
    }

    /// Umgebungsvariablen für den Befehl.
    pub fn env(&self) -> Vec<(&'static str, String)> {
        let mut env = vec![
            ("MKV2HEVC_EVENT", self.event.to_string()),
            ("MKV2HEVC_STATUS", self.status.to_string()),
            ("MKV2HEVC_TITLE", self.title.clone()),
            ("MKV2HEVC_SUMMARY", self.summary.clone()),
            ("MKV2HEVC_BODY", self.body.clone()),
        ];
        env.extend(self.extra.iter().cloned());
        env
    }
}

/// Führt den konfigurierten Befehl aus. `Ok(false)`: kein Befehl konfiguriert.
pub async fn send(cfg: &Notify, n: &Notification) -> Result<bool, String> {
    let command = cfg.command.trim();
    if command.is_empty() {
        return Ok(false);
    }
    let child = Command::new("sh")
        .arg("-c")
        .arg(command)
        .envs(n.env())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .output();
    let out = match tokio::time::timeout(TIMEOUT, child).await {
        Err(_) => return Err(format!("Zeitüberschreitung nach {} s", TIMEOUT.as_secs())),
        Ok(Err(e)) => return Err(format!("sh nicht startbar: {e}")),
        Ok(Ok(out)) => out,
    };
    if out.status.success() {
        Ok(true)
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let last = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
        Err(format!("{} {last}", out.status).trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Profiles;
    use crate::job::JobItem;
    use crate::scan::ScanType;

    fn job() -> Job {
        let item = |n: &str, status, message: Option<&str>| JobItem {
            src: format!("/in/{n}.mkv").into(),
            dest: format!("/out/Season 01/{n}.mkv").into(),
            scan: ScanType::Progressive,
            duration: Some(10.0),
            status,
            message: message.map(String::from),
            log: Some(format!("/logs/{n}.log").into()),
        };
        Job::new(
            "/out".into(),
            Profiles::default(),
            "ffmpeg".into(),
            vec![
                item("a", ItemStatus::Done, None),
                item("bär", ItemStatus::Failed, Some("ffmpeg exit status: 1: kaputt")),
                item("c", ItemStatus::Pending, None),
            ],
        )
    }

    #[test]
    fn finished_notification() {
        let n = Notification::finished(&job(), Duration::from_secs(3723));
        assert_eq!(n.status, "errors");
        assert!(n.title.is_ascii());
        assert!(n.title.contains("1 Fehler"));
        assert!(n.summary.contains("1 fertig, 1 Fehler, 0 übersprungen (Laufzeit 1:02:03)"));
        assert!(!n.summary.contains('\n'));
        assert!(n.body.contains("Fehlgeschlagen:\n- bär.mkv: ffmpeg exit status: 1: kaputt"));
        let env = n.env();
        assert!(env.contains(&("MKV2HEVC_FAILED", "1".into())));
        assert!(env.contains(&("MKV2HEVC_TOTAL", "3".into())));
    }

    #[test]
    fn item_failed_notification() {
        let n = Notification::item_failed(&job(), 1);
        assert_eq!((n.event, n.status), ("item_failed", "failed"));
        assert!(n.title.ends_with("Fehler bei Datei 2/3"));
        assert!(n.summary.starts_with("Fehler bei bär.mkv (Datei 2/3"));
        assert!(n.body.contains("noch 1 Datei(en) offen"));
        assert!(n.env().contains(&("MKV2HEVC_LOG", "/logs/bär.log".into())));
    }

    #[tokio::test]
    async fn runs_command_with_env() {
        let out = std::env::temp_dir().join(format!("mkv2hevc-notify-{}", std::process::id()));
        let n = Notification::item_failed(&job(), 1);
        let cfg = |command: String| Notify { command, ..Notify::default() };

        let cmd = format!("printf '%s|%s' \"$MKV2HEVC_EVENT\" \"$MKV2HEVC_MESSAGE\" > '{}'", out.display());
        assert_eq!(send(&cfg(cmd), &n).await, Ok(true));
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "item_failed|ffmpeg exit status: 1: kaputt");
        std::fs::remove_file(&out).unwrap();

        assert_eq!(send(&cfg("  ".into()), &n).await, Ok(false));
        let err = send(&cfg("echo boom >&2; exit 3".into()), &n).await.unwrap_err();
        assert!(err.contains("boom") && err.contains('3'), "{err}");
    }
}
