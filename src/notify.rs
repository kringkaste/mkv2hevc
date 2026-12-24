//! Notifications via a freely configurable shell command.
//!
//! The command from `[notify] command` runs via `sh -c` and receives the data
//! as `MKV2HEVC_*` environment variables (see [`Notification::env`]).

use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

use crate::config::Notify;
use crate::job::{ItemStatus, Job};
use crate::probe::fmt_duration;

/// Maximum runtime of the notification command.
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    /// `finished` or `item_failed`
    pub event: &'static str,
    /// `ok`, `errors` or `failed`
    pub status: &'static str,
    /// Short subject, guaranteed ASCII (for mail/HTTP headers).
    pub title: String,
    /// A single line.
    pub summary: String,
    /// Multi-line text including the summary.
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
    /// Summary at the end of a job.
    pub fn finished(job: &Job, elapsed: Duration) -> Self {
        let (done, failed, skipped) = counts(job);
        let host = hostname();
        let runtime = fmt_duration(elapsed.as_secs_f64());
        let summary = tr!(
            "notify.summary",
            id = job.id,
            host = host,
            done = done,
            failed = failed,
            skipped = skipped,
            runtime = runtime
        );
        let mut body = format!("{summary}\n{}\n", tr!("notify.target", path = job.target_dir.display()));
        for (status, heading) in [
            (ItemStatus::Failed, tr!("notify.heading_failed")),
            (ItemStatus::Skipped, tr!("notify.heading_skipped")),
        ] {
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
            tr!("notify.title_errors", failed = failed)
        } else {
            tr!("notify.title_ok", done = done)
        };
        let mut extra = common(job);
        extra.push(("MKV2HEVC_RUNTIME", runtime));
        Self {
            event: "finished",
            status: if failed > 0 { "errors" } else { "ok" },
            title: ascii(format!("mkv2hevc@{host}: {title}")),
            summary,
            body,
            extra,
        }
    }

    /// Immediate message when a single file fails.
    pub fn item_failed(job: &Job, idx: usize) -> Self {
        let item = &job.items[idx];
        let host = hostname();
        let pos = format!("{}/{}", idx + 1, job.items.len());
        let message = item.message.clone().unwrap_or_default();
        let summary = tr!(
            "notify.item_summary",
            file = name(&item.src),
            pos = pos,
            id = job.id,
            host = host,
            message = message
        );
        let log = item.log.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        let remaining = job.items[idx + 1..].iter().filter(|i| i.status == ItemStatus::Pending).count();
        let body = format!(
            "{summary}\n{}\n{}\nLog: {log}\n\n{}\n",
            tr!("notify.source", path = item.src.display()),
            tr!("notify.target", path = item.dest.display()),
            if remaining > 0 {
                tr!("notify.remaining", count = remaining)
            } else {
                tr!("notify.last_file")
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
            title: ascii(format!("mkv2hevc@{host}: {}", tr!("notify.title_item", pos = pos))),
            summary,
            body,
            extra,
        }
    }

    /// Environment variables for the command.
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

/// Runs the configured command. `Ok(false)`: no command configured.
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
        Err(_) => return Err(tr!("notify.timeout", secs = TIMEOUT.as_secs())),
        Ok(Err(e)) => return Err(format!("{}: {e}", tr!("common.cannot_start", cmd = "sh"))),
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
                item("bär", ItemStatus::Failed, Some("ffmpeg exit status: 1: broken")),
                item("c", ItemStatus::Pending, None),
            ],
        )
    }

    #[test]
    fn finished_notification() {
        let n = Notification::finished(&job(), Duration::from_secs(3723));
        assert_eq!(n.status, "errors");
        assert!(n.title.is_ascii());
        assert!(n.title.contains("1 error"));
        assert!(n.summary.contains("1 done, 1 failed, 0 skipped (runtime 1:02:03)"));
        assert!(!n.summary.contains('\n'));
        assert!(n.body.contains("Failed:\n- bär.mkv: ffmpeg exit status: 1: broken"));
        let env = n.env();
        assert!(env.contains(&("MKV2HEVC_FAILED", "1".into())));
        assert!(env.contains(&("MKV2HEVC_TOTAL", "3".into())));
    }

    #[test]
    fn item_failed_notification() {
        let n = Notification::item_failed(&job(), 1);
        assert_eq!((n.event, n.status), ("item_failed", "failed"));
        assert!(n.title.ends_with("Error in file 2/3"));
        assert!(n.summary.starts_with("Error in bär.mkv (file 2/3"));
        assert!(n.body.contains("1 file(s) remaining"));
        assert!(n.env().contains(&("MKV2HEVC_LOG", "/logs/bär.log".into())));
    }

    #[tokio::test]
    async fn runs_command_with_env() {
        let out = std::env::temp_dir().join(format!("mkv2hevc-notify-{}", std::process::id()));
        let n = Notification::item_failed(&job(), 1);
        let cfg = |command: String| Notify { command, ..Notify::default() };

        let cmd = format!("printf '%s|%s' \"$MKV2HEVC_EVENT\" \"$MKV2HEVC_MESSAGE\" > '{}'", out.display());
        assert_eq!(send(&cfg(cmd), &n).await, Ok(true));
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "item_failed|ffmpeg exit status: 1: broken");
        std::fs::remove_file(&out).unwrap();

        assert_eq!(send(&cfg("  ".into()), &n).await, Ok(false));
        let err = send(&cfg("echo boom >&2; exit 3".into()), &n).await.unwrap_err();
        assert!(err.contains("boom") && err.contains('3'), "{err}");
    }
}
