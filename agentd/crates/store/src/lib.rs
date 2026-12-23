use std::path::{Path, PathBuf};

use apexos_core::{Event, ImageSource};
use chrono::NaiveDate;
use tokio::fs::{self, File, OpenOptions};
use tokio::io::{AsyncWriteExt, BufWriter};
use tokio::sync::broadcast;

/// Replace raw base64 image payloads on `Event::UserPrompt` before logging to
/// `events-YYYY-MM-DD.jsonl` so multi-megabyte inline images don't bloat the
/// operational event log (`L-02`; full conversation transcripts live in
/// `sessions/<id>.jsonl`).
fn redact_event_for_log(event: Event) -> Event {
    match event {
        Event::UserPrompt {
            session,
            text,
            images,
        } if !images.is_empty() => Event::UserPrompt {
            session,
            text,
            images: images
                .into_iter()
                .map(|img| ImageSource {
                    media_type: img.media_type,
                    data: format!("[redacted base64, {} chars]", img.data.len()),
                })
                .collect(),
        },
        other => other,
    }
}

/// Subscribe to the event bus and write every event as a JSONL line.
///
/// Files are named `events-YYYY-MM-DD.jsonl` under `log_dir`.
/// Rolls to a new file automatically at date change.
/// Uses async `tokio::fs` IO so slow SD-card writes never stall Tokio worker threads (`L-02`).
pub async fn run_log_writer(log_dir: PathBuf, mut rx: broadcast::Receiver<Event>) {
    let mut current_date = today();
    let mut writer = open_writer(&log_dir, current_date).await;

    loop {
        match rx.recv().await {
            Ok(event) => {
                // Roll file at midnight.
                let now = today();
                if now != current_date {
                    current_date = now;
                    writer = open_writer(&log_dir, now).await;
                }

                if let Some(ref mut w) = writer {
                    let logged = redact_event_for_log(event);
                    let serialized = serde_json::to_value(&logged).map(|mut v| {
                        if let Some(obj) = v.as_object_mut() {
                            let now_local = chrono::Local::now();
                            obj.insert("_ts".into(), serde_json::json!(now_local.timestamp()));
                            obj.insert(
                                "_time".into(),
                                serde_json::json!(now_local.format("%H:%M:%S").to_string()),
                            );
                        }
                        v.to_string()
                    });
                    match serialized {
                        Ok(mut line) => {
                            line.push('\n');
                            let _ = w.write_all(line.as_bytes()).await;
                            let _ = w.flush().await;
                        }
                        Err(e) => eprintln!("[store] serialize error: {e}"),
                    }
                }
            }
            Err(broadcast::error::RecvError::Lagged(n)) => {
                eprintln!("[store] lagged — dropped {n} event(s)");
            }
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}

fn today() -> NaiveDate {
    chrono::Local::now().date_naive()
}

async fn open_writer(log_dir: &Path, date: NaiveDate) -> Option<BufWriter<File>> {
    if let Err(e) = fs::create_dir_all(log_dir).await {
        eprintln!("[store] cannot create log dir {}: {e}", log_dir.display());
        return None;
    }
    let path = log_dir.join(format!("events-{}.jsonl", date.format("%Y-%m-%d")));
    match OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .await
    {
        Ok(f) => {
            eprintln!("[store] logging → {}", path.display());
            Some(BufWriter::new(f))
        }
        Err(e) => {
            eprintln!("[store] open {}: {e}", path.display());
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apexos_core::SessionId;
    use tokio::sync::broadcast;

    #[tokio::test]
    async fn writes_events_to_jsonl() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = broadcast::channel(16);

        let log_dir = dir.path().to_path_buf();
        let handle = tokio::spawn(run_log_writer(log_dir.clone(), rx));

        tx.send(Event::UserPrompt {
            session: SessionId(1),
            text: "hello".into(),
            images: vec![],
        })
        .unwrap();
        tx.send(Event::AgentText {
            session: SessionId(1),
            delta: "hi".into(),
        })
        .unwrap();
        tx.send(Event::TurnComplete {
            session: SessionId(1),
        })
        .unwrap();

        // Give the writer task a moment to flush.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        drop(tx);
        let _ = handle.await;

        // First line is the user_prompt, last is turn_complete.
        let files: Vec<_> = std::fs::read_dir(&log_dir).unwrap().collect();
        assert_eq!(files.len(), 1);

        let content = std::fs::read_to_string(files[0].as_ref().unwrap().path()).unwrap();
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 3);

        // Each line is valid JSON with a "type" field.
        for line in &lines {
            let v: serde_json::Value = serde_json::from_str(line).unwrap();
            assert!(v.get("type").is_some(), "missing type field in: {line}");
        }

        let first: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(first["type"], "user_prompt");
        let last: serde_json::Value = serde_json::from_str(lines[2]).unwrap();
        assert_eq!(last["type"], "turn_complete");
    }

    #[tokio::test]
    async fn redacts_inline_base64_images_from_event_log() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = broadcast::channel(8);
        let handle = tokio::spawn(run_log_writer(dir.path().to_path_buf(), rx));

        tx.send(Event::UserPrompt {
            session: SessionId(2),
            text: "look".into(),
            images: vec![ImageSource {
                media_type: "image/png".into(),
                data: "A".repeat(4096),
            }],
        })
        .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        drop(tx);
        let _ = handle.await;

        let files: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        let content = std::fs::read_to_string(files[0].as_ref().unwrap().path()).unwrap();
        assert!(content.contains("[redacted base64, 4096 chars]"));
        assert!(!content.contains(&"A".repeat(128)));
    }

    #[tokio::test]
    async fn survives_lagged_receiver() {
        let dir = tempfile::tempdir().unwrap();
        // Tiny capacity to force a lag.
        let (tx, rx) = broadcast::channel(2);

        let handle = tokio::spawn(run_log_writer(dir.path().to_path_buf(), rx));

        // Flood the channel — some will be dropped due to lag.
        for i in 0..10 {
            let _ = tx.send(Event::UserPrompt {
                session: SessionId(i),
                text: format!("msg {i}"),
                images: vec![],
            });
        }

        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        drop(tx);
        let _ = handle.await;

        // Writer should have survived and written whatever it received.
        let files: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(files.len(), 1, "log file should exist even after lag");
    }
}
