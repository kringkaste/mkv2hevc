//! Arbeitet einen Auftrag sequenziell ab: ein ffmpeg-Prozess nach dem anderen.
//! Der Status wird nach jeder Änderung als JSON gesichert, damit ein
//! abgebrochener Batch später fortgesetzt werden kann.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, watch};

use crate::encode::{OutputFps, Progress, ProgressParser, build_args, shell_line};
use crate::config::Notify;
use crate::job::{ItemStatus, Job};
use crate::notify::{self, Notification};

#[derive(Debug)]
pub enum RunnerCmd {
    /// Aktuelle Datei abbrechen und mit der nächsten weitermachen.
    Skip,
    /// Ganzen Batch abbrechen (Auftrag bleibt fortsetzbar).
    Abort,
}

#[derive(Debug, Clone)]
pub enum RunnerEvent {
    Started { idx: usize, cmdline: String, log: PathBuf },
    Progress { idx: usize, progress: Progress },
    Log { line: String },
    ItemDone { idx: usize, status: ItemStatus, message: Option<String> },
    Finished { aborted: bool },
}

pub type Emit = Arc<dyn Fn(RunnerEvent) + Send + Sync>;

enum Outcome {
    Done,
    Skipped(String),
    Failed(String),
    Aborted,
}

pub fn spawn(
    job: Job,
    jobs_dir: PathBuf,
    logs_dir: PathBuf,
    notify: Notify,
    emit: Emit,
) -> mpsc::UnboundedSender<RunnerCmd> {
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(run(job, jobs_dir, logs_dir, notify, emit, rx));
    tx
}

/// Benachrichtigung senden und das Ergebnis ins Log-Fenster schreiben.
async fn send_notification(cfg: Notify, n: Notification, emit: Emit) {
    let line = match notify::send(&cfg, &n).await {
        Ok(false) => return,
        Ok(true) => format!("Benachrichtigung gesendet: {}", n.title),
        Err(e) => format!("!! Benachrichtigung fehlgeschlagen ({}): {e}", n.event),
    };
    emit(RunnerEvent::Log { line });
}

fn save(job: &Job, jobs_dir: &Path, emit: &Emit) {
    if let Err(e) = job.save(jobs_dir) {
        emit(RunnerEvent::Log { line: format!("!! Auftragsstatus nicht gespeichert: {e:#}") });
    }
}

async fn run(
    mut job: Job,
    jobs_dir: PathBuf,
    logs_dir: PathBuf,
    notify: Notify,
    emit: Emit,
    mut cmd_rx: mpsc::UnboundedReceiver<RunnerCmd>,
) {
    let started = Instant::now();
    let mut pending_notifications = Vec::new();
    job.reset_running();
    let log_dir = logs_dir.join(&job.id);
    for idx in 0..job.items.len() {
        if job.items[idx].status != ItemStatus::Pending {
            continue;
        }
        // Befehle, die zwischen zwei Dateien eingingen, verwerfen – außer Abbruch
        while let Ok(cmd) = cmd_rx.try_recv() {
            if matches!(cmd, RunnerCmd::Abort) {
                save(&job, &jobs_dir, &emit);
                emit(RunnerEvent::Finished { aborted: true });
                return;
            }
        }
        let stem = job.items[idx]
            .src
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let log = log_dir.join(format!("{:03}-{stem}.log", idx + 1));
        job.items[idx].status = ItemStatus::Running;
        job.items[idx].message = None;
        job.items[idx].log = Some(log.clone());
        save(&job, &jobs_dir, &emit);

        let outcome = run_item(&job, idx, &log, &emit, &mut cmd_rx).await;
        let item = &mut job.items[idx];
        let aborted = matches!(outcome, Outcome::Aborted);
        (item.status, item.message) = match outcome {
            Outcome::Done => (ItemStatus::Done, None),
            Outcome::Skipped(m) => (ItemStatus::Skipped, Some(m)),
            Outcome::Failed(m) => (ItemStatus::Failed, Some(m)),
            Outcome::Aborted => (ItemStatus::Pending, Some("abgebrochen".into())),
        };
        save(&job, &jobs_dir, &emit);
        emit(RunnerEvent::ItemDone {
            idx,
            status: job.items[idx].status,
            message: job.items[idx].message.clone(),
        });
        if aborted {
            emit(RunnerEvent::Finished { aborted: true });
            return;
        }
        if job.items[idx].status == ItemStatus::Failed && notify.on_failure {
            // im Hintergrund, damit die nächste Datei nicht auf den Befehl wartet
            let n = Notification::item_failed(&job, idx);
            pending_notifications.push(tokio::spawn(send_notification(notify.clone(), n, emit.clone())));
        }
    }
    // Kein Hinweis bei manuellem Abbruch (oben) – nur wenn der Auftrag durchgelaufen ist.
    for handle in pending_notifications {
        let _ = handle.await;
    }
    let elapsed = Duration::from_secs(started.elapsed().as_secs());
    send_notification(notify, Notification::finished(&job, elapsed), emit.clone()).await;
    emit(RunnerEvent::Finished { aborted: false });
}

fn part_path(dest: &Path) -> PathBuf {
    let mut s: OsString = dest.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

async fn run_item(
    job: &Job,
    idx: usize,
    log: &Path,
    emit: &Emit,
    cmd_rx: &mut mpsc::UnboundedReceiver<RunnerCmd>,
) -> Outcome {
    let item = &job.items[idx];
    if item.dest.exists() {
        return Outcome::Skipped("Ziel existiert bereits".into());
    }
    if let Some(dir) = item.dest.parent()
        && let Err(e) = tokio::fs::create_dir_all(dir).await
    {
        return Outcome::Failed(format!("Zielverzeichnis: {e}"));
    }
    let part = part_path(&item.dest);
    let _ = tokio::fs::remove_file(&part).await;

    let profile = job.profiles.for_scan(item.scan);
    let args = build_args(profile, item.scan, &item.src, &part);
    let cmdline = shell_line(&job.ffmpeg, &args);

    if let Some(dir) = log.parent() {
        let _ = tokio::fs::create_dir_all(dir).await;
    }
    let mut log_file = match tokio::fs::File::create(log).await {
        Ok(f) => Some(f),
        Err(e) => {
            emit(RunnerEvent::Log { line: format!("!! Logdatei {}: {e}", log.display()) });
            None
        }
    };
    if let Some(f) = log_file.as_mut() {
        let _ = f.write_all(format!("# {cmdline}\n\n").as_bytes()).await;
    }
    emit(RunnerEvent::Started { idx, cmdline, log: log.to_path_buf() });

    let mut child = match Command::new(&job.ffmpeg)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return Outcome::Failed(format!("{} nicht startbar: {e}", job.ffmpeg)),
    };

    // Bildrate der Ausgabe: stderr-Task liest sie, Fortschritts-Task nutzt sie
    let (fps_tx, fps_rx) = watch::channel(None::<f64>);

    // Fortschritt von stdout
    let stdout = child.stdout.take().expect("stdout piped");
    let emit_p = emit.clone();
    let progress_task = tokio::spawn(async move {
        let mut lines = BufReader::new(stdout).lines();
        let mut parser = ProgressParser::default();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(progress) = parser.feed(&line) {
                let progress = progress.with_frame_time(*fps_rx.borrow());
                emit_p(RunnerEvent::Progress { idx, progress });
            }
        }
    });

    // stderr ins Log und in die UI; die letzten Zeilen für Fehlermeldungen behalten
    let stderr = child.stderr.take().expect("stderr piped");
    let emit_l = emit.clone();
    let stderr_task = tokio::spawn(async move {
        let mut tail: Vec<String> = Vec::new();
        let mut reader = BufReader::new(stderr);
        let mut buf = Vec::new();
        let mut output_fps = OutputFps::default();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if let Some(f) = log_file.as_mut() {
                        let _ = f.write_all(&buf).await;
                    }
                    let line = String::from_utf8_lossy(&buf).trim_end().to_string();
                    if line.is_empty() {
                        continue;
                    }
                    if let Some(fps) = output_fps.feed(&line) {
                        let _ = fps_tx.send(Some(fps));
                    }
                    emit_l(RunnerEvent::Log { line: line.clone() });
                    tail.push(line);
                    if tail.len() > 5 {
                        tail.remove(0);
                    }
                }
            }
        }
        if let Some(f) = log_file.as_mut() {
            let _ = f.flush().await;
        }
        tail
    });

    let mut interrupted: Option<Outcome> = None;
    let status = tokio::select! {
        st = child.wait() => st,
        cmd = cmd_rx.recv() => {
            interrupted = Some(match cmd {
                Some(RunnerCmd::Skip) => Outcome::Skipped("vom Benutzer übersprungen".into()),
                Some(RunnerCmd::Abort) | None => Outcome::Aborted,
            });
            let _ = child.start_kill();
            child.wait().await
        }
    };
    let _ = progress_task.await;
    let tail = stderr_task.await.unwrap_or_default();

    if let Some(outcome) = interrupted {
        let _ = tokio::fs::remove_file(&part).await;
        return outcome;
    }
    match status {
        Ok(st) if st.success() => {
            if item.dest.exists() {
                return Outcome::Failed(format!("Ziel entstand während des Laufs, Ergebnis liegt in {}", part.display()));
            }
            match tokio::fs::rename(&part, &item.dest).await {
                Ok(()) => Outcome::Done,
                Err(e) => Outcome::Failed(format!("Umbenennen fehlgeschlagen: {e}")),
            }
        }
        Ok(st) => {
            let _ = tokio::fs::remove_file(&part).await;
            let last = tail.last().cloned().unwrap_or_default();
            Outcome::Failed(format!("ffmpeg {st}: {last}"))
        }
        Err(e) => {
            let _ = tokio::fs::remove_file(&part).await;
            Outcome::Failed(format!("Warten auf ffmpeg: {e}"))
        }
    }
}
