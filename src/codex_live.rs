//! Codex hält während der Schreibsitzung eine exklusive Sperre pro Thread.
//! Die leeren Dateien können nach dem Schließen bestehen bleiben.
use crate::claude_live::{LiveSession, LiveStatus};
use crate::claude_preview::is_codex_prompt;
use crate::claude_sessions::SessionScan;
use crate::codex_sessions::{is_compressed, rollout_files, rollout_name, turn_cwd, valid_id};
use crate::gitlab::time::parse_rfc3339;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const VERSION_CHECK: Duration = Duration::from_secs(10);

#[cfg(windows)]
fn locked(path: &Path) -> Option<bool> {
    let mut file = File::open(path).ok()?;
    // Ein Leseversuch im exklusiv gesperrten Bereich liefert selbst bei
    // Dateigröße 0 ERROR_LOCK_VIOLATION. Keine eigene Sperre anfordern.
    match file.read(&mut [0]) {
        Ok(_) => Some(false),
        Err(e) if e.raw_os_error() == Some(33) => Some(true),
        Err(_) => None,
    }
}

// flock und POSIX-Recordsperren sind unter Linux unabhängig. F_GETLK
// sieht den Writer daher nicht. Ein Snapshot für den ganzen Poll vermeidet,
// dass eine eigene Sperre den nicht blockierenden Codex-Start verhindert.
#[cfg(target_os = "linux")]
fn writer_locks(table: &str) -> HashSet<&str> {
    table
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            fields.next()?; // Nummer
            if fields.next()? != "FLOCK"
                || fields.next()? != "ADVISORY"
                || fields.next()? != "WRITE"
            {
                return None;
            }
            fields.next()?; // PID
            fields.next() // Gerät und Inode
        })
        .collect()
}

// /proc/locks nennt das Gerät des Superblocks. Auf btrfs-Subvolumes und
// overlayfs kann st_dev davon abweichen. mountinfo führt den Superblock-Wert.
#[cfg(target_os = "linux")]
fn mount_dev(mountinfo: &str, dir: &Path) -> Option<String> {
    // Leer-, Tab-, Zeilenumbruch- und Backslash-Zeichen sind oktal maskiert.
    fn unescape(raw: &str) -> String {
        let bytes = raw.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            let octal = bytes.get(i + 1..i + 4).and_then(|d| {
                let d = std::str::from_utf8(d).ok()?;
                u8::from_str_radix(d, 8).ok()
            });
            match (bytes[i], octal) {
                (b'\\', Some(b)) => {
                    out.push(b);
                    i += 4;
                }
                (b, _) => {
                    out.push(b);
                    i += 1;
                }
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }
    let (_, dev) = mountinfo
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let dev = fields.nth(2)?;
            let mount_point = unescape(fields.nth(1)?);
            dir.starts_with(&mount_point)
                .then_some((mount_point.len(), dev))
        })
        // Bei gleichem Einhängepunkt gilt die zuletzt eingehängte Zeile.
        .max_by_key(|(len, _)| *len)?;
    let (major, minor) = dev.split_once(':')?;
    Some(format!(
        "{:02x}:{:02x}",
        major.parse::<u32>().ok()?,
        minor.parse::<u32>().ok()?
    ))
}

#[cfg(target_os = "linux")]
fn writer_held(entry: &std::fs::DirEntry, locks: &HashSet<&str>, mount: &str) -> Option<bool> {
    use std::os::unix::fs::MetadataExt;
    let m = entry.metadata().ok()?;
    let own = format!("{:02x}:{:02x}", libc::major(m.dev()), libc::minor(m.dev()));
    let held = [own.as_str(), mount]
        .into_iter()
        .any(|dev| locks.contains(format!("{dev}:{}", m.ino()).as_str()));
    Some(held)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn locked(_path: &Path) -> Option<bool> {
    // Ohne abfragbare flock-Tabelle ließe sich die Sperre nur durch eine
    // eigene prüfen. Die könnte den nicht blockierenden Codex-Start
    // scheitern lassen. Codex Sessions erscheinen dort nur im Verlauf.
    None
}

#[cfg(windows)]
pub fn terminal_window(key: &str) -> Option<isize> {
    let id = key.strip_prefix("codex:").filter(|id| valid_id(id))?;
    let path = crate::codex_sessions::codex_home()?
        .join("thread-writer-locks")
        .join(format!("{id}.lock"));
    // Das eigene Handle vor der Abfrage schließen. Die Erstellungszeit
    // der leeren Datei kann von einer früheren Sitzung stammen.
    if !locked(&path)? {
        return None;
    }
    let hwnd = crate::claude_live::codex_window(&path)?;
    locked(&path)?.then_some(hwnd)
}

#[cfg(not(windows))]
pub fn terminal_window(_key: &str) -> Option<isize> {
    None
}

#[derive(Default)]
pub struct Targets(HashMap<String, (PathBuf, String)>);

impl Targets {
    pub fn from_scan(scan: &SessionScan) -> Self {
        Self(
            scan.all
                .values()
                // Die Repo-Zuordnung hat Vorrang, falls ein gelöschter
                // Worktree durch den Startordner ersetzt wurde.
                .chain(scan.entries.iter().map(|entry| &entry.session))
                .filter_map(|s| {
                    let path = s.rollout.as_ref()?;
                    Some((s.id.clone(), (path.clone(), s.resume_dir().into())))
                })
                .collect(),
        )
    }
}

#[derive(Clone, Default)]
struct Cursor {
    path: PathBuf,
    offset: u64,
    prompt_offset: u64,
    cwd: Option<String>,
    status: Option<LiveStatus>,
    since: i64,
    question: Option<String>,
}

impl Cursor {
    fn event(&mut self, v: &Value) {
        if let Some(cwd) = turn_cwd(v) {
            self.cwd = Some(cwd);
            return;
        }
        if is_codex_prompt(v) {
            self.prompt_offset = self.offset;
            return;
        }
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
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        if self.path == path && self.offset <= len {
            if self.offset < len {
                self.read_events(&mut file, len, false)?;
            }
            return Ok(());
        }

        // Ein Turn kann mehr als 8 MiB Werkzeugausgaben enthalten. Ohne
        // Status das Fenster erweitern und in Zeitreihenfolge auswerten,
        // damit auch Antworten auf frühere Rückfragen berücksichtigt werden.
        let mut window = 8 * 1024 * 1024;
        loop {
            let start = len.saturating_sub(window);
            let mut initial = Self {
                path: path.to_owned(),
                offset: start,
                ..Self::default()
            };
            initial.read_events(&mut file, len, start > 0)?;
            if start == 0 || initial.status.is_some() {
                *self = initial;
                return Ok(());
            }
            window = window.saturating_mul(4);
        }
    }

    fn read_events(&mut self, file: &mut File, len: u64, cut: bool) -> std::io::Result<()> {
        file.seek(SeekFrom::Start(self.offset))?;
        let mut reader = BufReader::new(file.take(len - self.offset));
        // Bei einem Sprung ins Dateiende die angeschnittene Zeile überspringen.
        if cut {
            self.offset += reader.skip_until(b'\n')? as u64;
        }
        let mut line = Vec::new();
        loop {
            line.clear();
            reader.read_until(b'\n', &mut line)?;
            if !line.ends_with(b"\n") {
                break;
            }
            self.offset += line.len() as u64;
            if let Ok(v) = serde_json::from_slice(&line) {
                self.event(&v);
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Snapshot {
    held: HashSet<String>,
    cwd_mismatch: bool,
    last_version_check: Option<Instant>,
    newer_rollout: bool,
    cursors: HashMap<String, Cursor>,
    pub live: Vec<LiveSession>,
}

impl Snapshot {
    /// Eine Schreibsperre kann bereits vor dem ersten Scan des Rollouts vorliegen.
    pub fn writer_locked(&self, key: &str) -> bool {
        self.held.contains(key)
    }

    pub fn changed(&self, previous: &Self) -> bool {
        // Ein neuer turn_context kann erst nach dem Scan zur Sperre
        // erscheinen. Dann die Repo-Zuordnung ebenfalls erneuern.
        self.held != previous.held
            || self.newer_rollout
            || (self.cwd_mismatch && !previous.cwd_mismatch)
            || self.cursors.iter().any(|(key, cursor)| {
                cursor.prompt_offset != 0
                    && previous.cursors.get(key).is_none_or(|old| {
                        old.path != cursor.path || old.prompt_offset != cursor.prompt_offset
                    })
            })
    }

    // Die Sperre kann vor dem ersten Prompt oder vor dem Entpacken
    // eines fortgesetzten Rollouts erscheinen.
    /// Was ein weiterer Scan klären soll: abweichender Arbeitsordner und
    /// gesperrte Threads ohne lesbaren Rollout (z. B. Subagenten,
    /// gepackte Rollouts). `None`, wenn nichts offen ist.
    pub fn discovery_key(&self) -> Option<(bool, Vec<String>)> {
        let mut open: Vec<String> = self
            .held
            .iter()
            .filter(|key| !self.cursors.contains_key(*key))
            .cloned()
            .collect();
        if !self.cwd_mismatch && open.is_empty() {
            return None;
        }
        open.sort();
        Some((self.cwd_mismatch, open))
    }

    /// Nur eine vollständige Sperrprüfung ersetzt den letzten Stand.
    /// Bei `None` bleiben bekannte Sperren erhalten und Fortsetzen gesperrt.
    pub fn poll(&self, home: &Path, targets: &Targets) -> Option<Self> {
        // Ohne abfragbare Sperren wie bisher nur den Verlauf anbieten.
        if !cfg!(any(windows, target_os = "linux")) {
            return Some(Self::default());
        }
        match std::fs::read_dir(home.join("thread-writer-locks")) {
            Ok(entries) => self.poll_entries(home, targets, entries),
            // Codex legt den Ordner erst mit der ersten Sperre an.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && self.held.is_empty() => {
                Some(Self::default())
            }
            Err(_) => None,
        }
    }

    fn poll_entries(
        &self,
        home: &Path,
        targets: &Targets,
        entries: impl Iterator<Item = std::io::Result<std::fs::DirEntry>>,
    ) -> Option<Self> {
        let mut next = Self::default();
        #[cfg(target_os = "linux")]
        let table = std::fs::read_to_string("/proc/locks").ok()?;
        #[cfg(target_os = "linux")]
        let locks = writer_locks(&table);
        #[cfg(target_os = "linux")]
        let mount = std::fs::read_to_string("/proc/self/mountinfo")
            .ok()
            .zip(home.join("thread-writer-locks").canonicalize().ok())
            .and_then(|(info, dir)| mount_dev(&info, &dir));
        for entry in entries {
            let entry = entry.ok()?;
            let path = entry.path();
            let Some(id) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".lock"))
            else {
                continue;
            };
            if !valid_id(id) {
                continue;
            }
            if !entry.file_type().ok()?.is_file() {
                return None;
            }
            #[cfg(target_os = "linux")]
            let held = writer_held(&entry, &locks, mount.as_deref()?)?;
            #[cfg(not(target_os = "linux"))]
            let held = locked(&path)?;
            if !held {
                continue;
            }
            let key = format!("codex:{id}");
            next.held.insert(key.clone());
            // Nur interaktive Sessions mit bekanntem Rollout.
            let Some((rollout, cwd)) = targets.0.get(&key) else {
                continue;
            };
            let mut cursor = self.cursors.get(&key).cloned().unwrap_or_default();
            let resolved = !is_compressed(rollout) && cursor.update(rollout).is_ok();
            if !resolved {
                cursor = Cursor::default();
            }
            // Den beim Scan gewählten Startordner beibehalten, wenn der
            // protokollierte Worktree inzwischen entfernt wurde.
            let live_cwd = cursor
                .cwd
                .as_ref()
                .filter(|dir| *dir == cwd || Path::new(dir).is_dir())
                .unwrap_or(cwd);
            next.cwd_mismatch |= live_cwd != cwd;
            next.live.push(LiveSession {
                // Codex kann viele Threads über denselben Server bedienen.
                // Der Sperre lässt sich kein Terminal eindeutig zuordnen.
                pid: 0,
                session_id: key.clone(),
                cwd: live_cwd.clone(),
                status: cursor.status.unwrap_or(LiveStatus::Open),
                status_since_ms: cursor.since,
                name: None,
                proc_start: None,
            });
            if resolved {
                next.cursors.insert(key, cursor);
            }
        }
        // Ein Revert kann die Sperre und die alte Datei unverändert lassen.
        // Nur die Dateinamen vergleichen, den Scan erst bei einer neueren
        // Version anstoßen. Ungelöste Sperren behandelt discovery_key().
        if !next.cursors.is_empty() {
            let last = self.last_version_check.unwrap_or_else(Instant::now);
            next.last_version_check = Some(last);
            if last.elapsed() >= VERSION_CHECK {
                next.newer_rollout = next.has_newer_rollout(home);
                next.last_version_check = Some(Instant::now());
            }
        }
        Some(next)
    }

    fn has_newer_rollout(&self, home: &Path) -> bool {
        let current: HashMap<_, _> = self
            .cursors
            .iter()
            .filter_map(|(key, cursor)| {
                Some((
                    key.strip_prefix("codex:")?,
                    rollout_name(&cursor.path).map(|name| name.version),
                ))
            })
            .collect();
        rollout_files(home).any(|file| {
            rollout_name(file.path()).is_some_and(|name| {
                current
                    .get(name.thread)
                    .is_some_and(|version| Some(name.version) > *version)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    const ID: &str = "019b1122-aabb-7ccd-8eff-000011112222";

    #[cfg(target_os = "linux")]
    #[test]
    fn lock_table_ignores_readers_waiters_and_posix_locks() {
        let locks = writer_locks(
            "1: FLOCK  ADVISORY  READ 1 08:02:100 0 EOF
2: POSIX ADVISORY WRITE 2 08:02:200 0 EOF
3: FLOCK ADVISORY WRITE 3 08:02:300 0 EOF
4: -> FLOCK ADVISORY WRITE 4 08:02:400 0 EOF",
        );
        assert_eq!(locks, HashSet::from(["08:02:300"]));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn mountinfo_gives_the_superblock_device_of_the_deepest_mount() {
        let info = "22 1 0:21 / / rw - ext4 /dev/sda1 rw
40 22 0:45 / /home rw - btrfs /dev/sdb1 rw
41 40 0:46 /@codex /home/me/.codex\\040x rw - btrfs /dev/sdb1 rw
42 40 0:47 / /home/m rw - tmpfs tmpfs rw";
        let dev = |dir: &str| mount_dev(info, Path::new(dir));
        assert_eq!(
            dev("/home/me/.codex x/thread-writer-locks").as_deref(),
            Some("00:2e")
        );
        assert_eq!(dev("/home/me/.codex").as_deref(), Some("00:2d"));
        assert_eq!(dev("/etc").as_deref(), Some("00:15"));
    }

    #[test]
    fn directory_iteration_error_invalidates_the_poll() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join("thread-writer-locks")).unwrap();
        let entries = std::iter::once(Err(std::io::ErrorKind::PermissionDenied.into()));
        assert!(Snapshot::default()
            .poll_entries(home.path(), &Targets::default(), entries)
            .is_none());
    }

    #[test]
    fn lock_disappearing_after_enumeration_invalidates_the_poll() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("thread-writer-locks");
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join(format!("{ID}.lock"));
        File::create(&path).unwrap();
        let entry = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(Snapshot::default()
            .poll_entries(home.path(), &Targets::default(), std::iter::once(Ok(entry)))
            .is_none());
    }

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
        writeln!(
            file,
            "{}",
            json!({"type":"turn_context","payload":{"cwd":home.path()}})
        )
        .unwrap();
        let moved = poll(&complete);
        assert!(moved.changed(&complete));
        assert!(moved.discovery_key().is_some());
        // Der erste Poll mit bekanntem Rollout kann schon weiter sein als
        // der Scan, auch wenn die Sperre vorher bereits bekannt war.
        let unresolved = complete.poll(home.path(), &Targets::default()).unwrap();
        assert!(poll(&unresolved).changed(&unresolved));
        assert_eq!(Path::new(&moved.live[0].cwd), home.path());
        assert!(!poll(&moved).changed(&moved));
        drop(lock);
        let closed = poll(&complete);
        assert!(closed.live.is_empty());
        assert!(closed.changed(&complete));
    }

    #[test]
    fn revert_with_unchanged_lock_discovers_new_rollout() {
        use crate::codex_sessions::{merge, CodexCache};
        use crate::git::RepoInfo;
        use std::fs;

        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("sessions");
        let locks = home.path().join("thread-writer-locks");
        let repo = home.path().join("repo");
        let subdir = repo.join("src");
        for path in [&dir, &locks, &subdir] {
            fs::create_dir_all(path).unwrap();
        }
        let lock = File::create(locks.join(format!("{ID}.lock"))).unwrap();
        lock.lock().unwrap();
        let name = format!("rollout-2026-12-17T10-00-00-{ID}");
        let write = |suffix: &str, cwd: &Path, status: &str| {
            let meta = json!({"type":"session_meta","payload":{"id":ID,"cwd":repo}});
            let turn = json!({"type":"turn_context","payload":{"cwd":cwd}});
            let prompt =
                json!({"type":"event_msg","payload":{"type":"user_message","message":status}});
            let event = json!({"type":"event_msg","payload":{"type":status}});
            fs::write(
                dir.join(format!("{name}{suffix}.jsonl")),
                format!("{meta}\n{turn}\n{prompt}\n{event}\n"),
            )
            .unwrap();
        };
        let repos = [RepoInfo::new(repo.clone(), "main".into(), false, false)];
        let mut cache = CodexCache::default();
        let mut scan = || {
            let mut found = SessionScan::default();
            merge(home.path(), &repos, &mut cache, &mut found);
            Targets::from_scan(&found)
        };
        write("", &repo, "task_complete");
        let targets = scan();
        let mut old = Snapshot::default().poll(home.path(), &targets).unwrap();
        assert_eq!(old.live[0].status, LiveStatus::Idle);
        write(
            "_019b1122-aabb-7ccd-8eff-000011112223",
            &subdir,
            "task_started",
        );
        assert!(!old.poll(home.path(), &targets).unwrap().changed(&old));
        old.last_version_check = Some(Instant::now() - VERSION_CHECK);
        let detected = old.poll(home.path(), &targets).unwrap();
        assert!(detected.changed(&old));
        let refreshed = scan();
        let mut new = detected.poll(home.path(), &refreshed).unwrap();
        assert_eq!(new.live[0].status, LiveStatus::Busy);
        assert_eq!(Path::new(&new.live[0].cwd), subdir);
        new.last_version_check = Some(Instant::now() - VERSION_CHECK);
        assert!(!new.poll(home.path(), &refreshed).unwrap().changed(&new));
    }

    #[test]
    fn switching_rollouts_resets_even_at_the_same_length() {
        let home = tempfile::tempdir().unwrap();
        let first = home.path().join("first.jsonl");
        let next = home.path().join("next.jsonl");
        let cwd = json!({"type":"turn_context","payload":{"cwd":"old"}});
        let question = json!({"type":"response_item","payload":{
            "type":"function_call","name":"request_user_input","call_id":"q"}});
        let old = format!("{cwd}\n{question}\n");
        let done = json!({"type":"event_msg","payload":{"type":"task_complete"}}).to_string();
        std::fs::write(&first, &old).unwrap();
        std::fs::write(&next, format!("{done:width$}\n", width = old.len() - 1)).unwrap();

        let mut cursor = Cursor::default();
        cursor.update(&first).unwrap();
        assert_eq!(cursor.status, Some(LiveStatus::Waiting));
        let offset = cursor.offset;
        cursor.update(&next).unwrap();
        assert_eq!(cursor.offset, offset);
        assert_eq!(cursor.status, Some(LiveStatus::Idle));
        assert_eq!(cursor.cwd, None);
        assert_eq!(cursor.question, None);
    }

    #[test]
    fn opening_during_large_turn_finds_status_even_before_the_initial_window() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        let start = json!({"type":"event_msg","payload":{"type":"task_started"}});
        let question = json!({"type":"response_item","timestamp":"2026-12-17T01:00:00Z",
            "payload":{"type":"function_call","name":"request_user_input","call_id":"q"}});
        let answer = json!({"type":"response_item","payload":{
            "type":"function_call_output","call_id":"q"}});
        let large = "x".repeat(8 * 1024 * 1024);
        let open = |path: &Path| {
            let mut cursor = Cursor::default();
            cursor.update(path).unwrap();
            cursor
        };
        writeln!(file, "{start}").unwrap();
        writeln!(file, r#"{{"data":"{large}"}}"#).unwrap();
        assert_eq!(open(file.path()).status, Some(LiveStatus::Busy));
        writeln!(file, "{question}").unwrap();
        writeln!(file, r#"{{"data":"{large}"}}"#).unwrap();
        let waiting = open(file.path());
        assert_eq!(waiting.status, Some(LiveStatus::Waiting));
        assert!(waiting.since > 0);
        writeln!(file, "{answer}").unwrap();
        assert_eq!(open(file.path()).status, Some(LiveStatus::Busy));
    }

    #[test]
    fn large_appends_preserve_state_and_read_events_before_the_tail() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        let mut cursor = Cursor::default();
        let path = file.path().to_owned();
        writeln!(
            file,
            "{}",
            json!({"type":"turn_context","payload":{"cwd":"repo"}})
        )
        .unwrap();
        writeln!(
            file,
            "{}",
            json!({"type":"event_msg","payload":{"type":"task_started"}})
        )
        .unwrap();
        cursor.update(&path).unwrap();
        assert_eq!(cursor.status, Some(LiveStatus::Busy));

        let question = json!({"type":"response_item","timestamp":"2026-12-17T01:00:00Z",
            "payload":{"type":"function_call","name":"request_user_input","call_id":"q"}});
        writeln!(file, "{question}").unwrap();
        let large = "x".repeat(8 * 1024 * 1024);
        writeln!(file, r#"{{"data":"{large}"}}"#).unwrap();
        cursor.update(&path).unwrap();
        assert_eq!(cursor.status, Some(LiveStatus::Waiting));
        assert!(cursor.since > 0);
        let since = cursor.since;
        writeln!(file, r#"{{"data":"{large}"}}"#).unwrap();
        cursor.update(&path).unwrap();
        assert_eq!(cursor.status, Some(LiveStatus::Waiting));
        assert_eq!(cursor.since, since);
        assert_eq!(cursor.cwd.as_deref(), Some("repo"));
        writeln!(
            file,
            "{}",
            json!({"type":"response_item","payload":{
            "type":"function_call_output","call_id":"q"}})
        )
        .unwrap();
        cursor.update(&path).unwrap();
        assert_eq!(cursor.status, Some(LiveStatus::Busy));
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
