//! Codex hält während der Schreibsitzung eine exklusive Sperre pro Thread.
//! Die leeren Dateien können nach dem Schließen bestehen bleiben.
use crate::claude_live::{LiveSession, LiveStatus};
use crate::claude_sessions::SessionScan;
use crate::codex_sessions::valid_id;
use crate::gitlab::time::parse_rfc3339;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[cfg(windows)]
fn locked(mut file: File) -> bool {
    // Ein Leseversuch im exklusiv gesperrten Bereich liefert selbst bei
    // Dateigröße 0 ERROR_LOCK_VIOLATION. Keine eigene Sperre anfordern.
    matches!(file.read(&mut [0]), Err(e) if e.raw_os_error() == Some(33))
}

#[cfg(not(windows))]
fn locked(file: File) -> bool {
    // POSIX-Lesezugriffe beachten die advisory locks nicht. Der kurzzeitige
    // Shared-Lock wird beim Schließen des Handles wieder freigegeben.
    matches!(
        file.try_lock_shared(),
        Err(std::fs::TryLockError::WouldBlock)
    )
}

#[cfg(windows)]
pub(crate) fn lock_creation(key: &str) -> Option<u64> {
    use std::os::windows::fs::MetadataExt;
    let id = key.strip_prefix("codex:").filter(|id| valid_id(id))?;
    let path = crate::codex_sessions::codex_home()?
        .join("thread-writer-locks")
        .join(format!("{id}.lock"));
    let file = File::open(path).ok()?;
    let created = file.metadata().ok()?.creation_time();
    locked(file).then_some(created)
}

#[cfg(windows)]
pub fn focus_terminal(key: &str) -> bool {
    lock_creation(key).is_some_and(crate::claude_live::focus_codex_window)
}

#[cfg(not(windows))]
pub fn focus_terminal(_key: &str) -> bool {
    false
}

#[derive(Default)]
pub struct Targets(HashMap<String, (PathBuf, String)>);

impl Targets {
    pub fn from_scan(scan: &SessionScan) -> Self {
        Self(
            scan.entries
                .iter()
                .filter_map(|entry| {
                    let s = &entry.session;
                    Some((s.id.clone(), (s.rollout.clone()?, s.cwd.clone())))
                })
                .collect(),
        )
    }
}

#[derive(Clone, Default)]
struct Cursor {
    offset: u64,
    status: Option<LiveStatus>,
    since: i64,
    question: Option<String>,
}

impl Cursor {
    fn event(&mut self, v: &Value) {
        let p = &v["payload"];
        let status = match (v["type"].as_str(), p["type"].as_str()) {
            (Some("event_msg"), Some("task_started" | "turn_started")) => LiveStatus::Busy,
            (Some("event_msg"), Some("task_complete" | "turn_complete")) => LiveStatus::Idle,
            (Some("event_msg"), Some("turn_aborted" | "task_aborted")) => LiveStatus::Open,
            // Asynchrone Rückfragen blockieren den Agenten nicht. Nur ein
            // ausstehender synchroner Aufruf belegt den Wartezustand.
            (Some("response_item"), Some("function_call")) if p["name"] == "request_user_input" => {
                let Some(id) = p["call_id"].as_str() else {
                    return;
                };
                self.question = Some(id.into());
                LiveStatus::Waiting
            }
            (Some("response_item"), Some("function_call_output"))
                if self.question.is_some() && self.question.as_deref() == p["call_id"].as_str() =>
            {
                LiveStatus::Busy
            }
            _ => return,
        };
        if status != LiveStatus::Waiting {
            self.question = None;
        }
        self.status = Some(status);
        self.since = v["timestamp"]
            .as_str()
            .and_then(parse_rfc3339)
            .unwrap_or_default()
            * 1000;
    }

    fn update(&mut self, path: &Path) -> std::io::Result<()> {
        // Beim ersten Öffnen nur das Ende lesen. Danach ausschließlich
        // vollständige, neu angehängte Zeilen übernehmen.
        const LIMIT: u64 = 8 * 1024 * 1024;
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        if self.offset > len || len - self.offset > LIMIT {
            *self = Self::default();
            self.offset = len.saturating_sub(LIMIT);
        }
        if self.offset == len {
            return Ok(());
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut buf = Vec::new();
        file.take(len - self.offset).read_to_end(&mut buf)?;
        for line in buf.split_inclusive(|&b| b == b'\n') {
            if !line.ends_with(b"\n") {
                break;
            }
            self.offset += line.len() as u64;
            if let Ok(v) = serde_json::from_slice(line) {
                self.event(&v);
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Snapshot {
    held: HashSet<String>,
    cursors: HashMap<String, Cursor>,
    pub live: Vec<LiveSession>,
}

impl Snapshot {
    pub fn changed(&self, previous: &Self) -> bool {
        self.held != previous.held
    }

    pub fn poll(&self, home: &Path, targets: &Targets) -> Option<Self> {
        let mut next = Self::default();
        for entry in std::fs::read_dir(home.join("thread-writer-locks"))
            .ok()?
            .flatten()
        {
            let path = entry.path();
            let Some(id) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".lock"))
            else {
                continue;
            };
            if !valid_id(id)
                || !entry.file_type().is_ok_and(|t| t.is_file())
                || !File::open(&path).is_ok_and(locked)
            {
                continue;
            }
            let key = format!("codex:{id}");
            next.held.insert(key.clone());
            // Nur interaktive Sessions in den konfigurierten Repos.
            let Some((rollout, cwd)) = targets.0.get(&key) else {
                continue;
            };
            let mut cursor = self.cursors.get(&key).cloned().unwrap_or_default();
            if cursor.update(rollout).is_err() {
                cursor = Cursor::default();
            }
            next.live.push(LiveSession {
                // Codex kann viele Threads über denselben Server bedienen.
                // Der Sperre lässt sich kein Terminal eindeutig zuordnen.
                pid: 0,
                session_id: key.clone(),
                cwd: cwd.clone(),
                status: cursor.status.unwrap_or(LiveStatus::Open),
                status_since_ms: cursor.since,
                name: None,
                proc_start: None,
            });
            next.cursors.insert(key, cursor);
        }
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    const ID: &str = "019b1122-aabb-7ccd-8eff-000011112222";

    #[test]
    fn only_a_held_lock_opens_a_known_session() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("thread-writer-locks");
        std::fs::create_dir(&dir).unwrap();
        let lock = File::create(dir.join(format!("{ID}.lock"))).unwrap();
        let path = home.path().join("rollout.jsonl");
        let mut file = File::create(&path).unwrap();
        let key = format!("codex:{ID}");
        let targets = Targets(HashMap::from([(key.clone(), (path, "repo".into()))]));
        let poll = |s: &Snapshot| s.poll(home.path(), &targets).unwrap();
        let before = poll(&Snapshot::default());
        assert!(before.live.is_empty());
        lock.lock().unwrap();
        let opened = poll(&before);
        assert!(opened.changed(&before));
        assert_eq!(opened.live.len(), 1);
        assert_eq!(opened.live[0].session_id, key);
        assert_eq!(opened.live[0].status, LiveStatus::Open);
        assert!(opened
            .poll(home.path(), &Targets::default())
            .unwrap()
            .live
            .is_empty());
        writeln!(file,"{}",json!({"timestamp":"2026-12-17T01:00:00Z","type":"event_msg","payload":{"type":"task_started"}})).unwrap();
        let busy = poll(&opened);
        assert_eq!(busy.live[0].status, LiveStatus::Busy);
        assert!(busy.live[0].status_since_ms > 0);
        let done = json!({"type":"event_msg","payload":{"type":"task_complete"}}).to_string();
        write!(file, "{}", &done[..10]).unwrap();
        let partial = poll(&busy);
        assert_eq!(partial.live[0].status, LiveStatus::Busy);
        writeln!(file, "{}", &done[10..]).unwrap();
        let complete = poll(&partial);
        assert_eq!(complete.live[0].status, LiveStatus::Idle);
        drop(lock);
        let closed = poll(&complete);
        assert!(closed.live.is_empty());
        assert!(closed.changed(&complete));
    }

    #[test]
    fn only_blocking_questions_wait_for_the_matching_reply() {
        let mut cursor = Cursor::default();
        cursor.event(&json!({"type":"event_msg","payload":{"type":"task_started"}}));
        cursor.event(&json!({"type":"response_item","payload":{"type":"function_call","name":"request_user_input_async","call_id":"async"}}));
        assert_eq!(cursor.status, Some(LiveStatus::Busy));
        cursor.event(&json!({"type":"response_item","payload":{"type":"function_call","name":"request_user_input","call_id":"sync"}}));
        cursor.event(&json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"async"}}));
        assert_eq!(cursor.status, Some(LiveStatus::Waiting));
        cursor.event(&json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"sync"}}));
        assert_eq!(cursor.status, Some(LiveStatus::Busy));
        cursor.event(&json!({"type":"event_msg","payload":{"type":"turn_aborted"}}));
        assert_eq!(cursor.status, Some(LiveStatus::Open));
    }
}
