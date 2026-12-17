//! Lokale Codex-Rollouts. Der optionale Namensindex enthält keine
//! Projektpfade. Der letzte turn_context bestimmt den Arbeitsordner.
use crate::claude_preview::{
    prepend_history, read_preview_until, CodexMessages, PreviewItem, PreviewRole, MAX_CHARS,
    PREVIEW_ITEMS,
};
use crate::claude_sessions::{
    assign_to_repos, native_path, session_targets, AiSession, SessionScan, HEAD_BYTES, TAIL_BYTES,
};
use crate::git::RepoInfo;
use crate::work_week::LogPart;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub fn codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(directories::BaseDirs::new()?.home_dir().join(".codex")))
}

#[derive(Default)]
pub struct CodexCache(HashMap<PathBuf, Cached>);

struct Cached {
    modified: SystemTime,
    len: u64,
    rollout: Option<Rollout>,
    // Ein unveränderlicher Rollout kann an mehreren Stellen geteilt sein.
    prefixes: HashMap<u64, (Rollout, Vec<PreviewItem>)>,
}

#[derive(Clone)]
struct Rollout {
    session: AiSession,
    base: Option<HistoryBase>,
}

#[derive(Clone, serde::Deserialize)]
struct HistoryBase {
    // Trotz des Feldnamens ist dies die Rollout-ID aus dem Dateinamen.
    thread_id: String,
    end_byte_offset: u64,
}

fn titles(home: &Path) -> HashMap<String, String> {
    let mut titles = HashMap::new();
    if let Ok(file) = File::open(home.join("session_index.jsonl")) {
        for line in BufReader::new(file).split(b'\n').map_while(Result::ok) {
            let Ok(v) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            if let (Some(id), Some(name)) = (v["id"].as_str(), v["thread_name"].as_str()) {
                if !name.trim().is_empty() {
                    titles.insert(format!("codex:{id}"), name.to_owned());
                }
            }
        }
    }
    titles
}

// Auch für Profile mit einem frei konfigurierbaren Befehls-Template.
pub(crate) fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

pub(crate) fn is_compressed(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.as_encoded_bytes().ends_with(b".jsonl.zst"))
}

pub(crate) struct RolloutName<'a> {
    pub thread: &'a str,
    /// Zeitstempel und UUIDv7 des Rollouts. Bis zum ersten Revert ist sie die Thread-ID.
    pub version: (&'a str, &'a str),
}

pub(crate) fn rollout_name(path: &Path) -> Option<RolloutName<'_>> {
    let name = path.file_name()?.to_str()?;
    let stem = name
        .strip_suffix(".jsonl.zst")
        .or_else(|| name.strip_suffix(".jsonl"))?;
    let (timestamp, ids) = stem.strip_prefix("rollout-")?.split_at_checked(19)?;
    let ids = ids.strip_prefix('-')?;
    let (thread, rollout) = ids.split_once('_').unwrap_or((ids, ids));
    (valid_id(thread) && valid_id(rollout)).then_some(RolloutName {
        thread,
        version: (timestamp, rollout),
    })
}

pub(crate) fn rollout_files(home: &Path) -> impl Iterator<Item = walkdir::DirEntry> {
    walkdir::WalkDir::new(home.join("sessions"))
        .max_depth(4)
        .into_iter()
        .flatten()
        .filter(|file| {
            let path = file.path();
            file.file_type().is_file()
                && (path.extension().is_some_and(|s| s == "jsonl") || is_compressed(path))
        })
}

/// Bei zstd ist kein Sprung ans Dateiende möglich. Nur die letzten
/// `limit` Bytes behalten und melden, ob der Anfang abgeschnitten wurde.
pub(crate) fn stream_tail(mut reader: impl Read, limit: u64) -> io::Result<(Vec<u8>, bool)> {
    let mut tail = Vec::new();
    let mut cut = false;
    loop {
        let n = reader.by_ref().take(limit).read_to_end(&mut tail)?;
        if tail.len() > limit as usize {
            tail.drain(..tail.len() - limit as usize);
            cut = true;
        }
        if n == 0 || n < limit as usize {
            return Ok((tail, cut));
        }
    }
}

/// Nur der Beginn der Metadaten muss im Kopf liegen. Insbesondere die
/// Werkzeugdefinitionen können die Zeile weit über HEAD_BYTES verlängern.
fn read_meta(
    reader: &mut impl BufRead,
    path: &Path,
    modified: SystemTime,
) -> io::Result<Option<Rollout>> {
    let mut bytes = 0;
    let mut line = Vec::new();
    while bytes < HEAD_BYTES {
        line.clear();
        let n = reader.read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        if let Ok(v) = serde_json::from_slice::<Value>(&line) {
            if v["type"] == "session_meta" {
                let meta = &v["payload"];
                return Ok(from_meta(meta, path, modified).map(|session| Rollout {
                    session,
                    base: serde_json::from_value(meta["history_base"].clone()).ok(),
                }));
            }
        }
    }
    Ok(None)
}

fn from_meta(meta: &Value, path: &Path, modified: SystemTime) -> Option<AiSession> {
    let last_activity = modified
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    // Codex INTERACTIVE_SESSION_SOURCES, dazu ältere Rollouts ohne Quelle.
    let source = &meta["source"];
    let interactive = source.is_null()
        || matches!(
            source.as_str(),
            Some("cli" | "vscode" | "atlas" | "chatgpt")
        )
        || matches!(source["custom"].as_str(), Some("atlas" | "chatgpt"));
    if !interactive
        || matches!(
            meta["thread_source"].as_str(),
            Some("subagent" | "memory_consolidation" | "guardian_review")
        )
    {
        return None;
    }
    let id = meta["id"]
        .as_str()
        .or_else(|| meta["session_id"].as_str())?;
    if !valid_id(id) {
        return None;
    }
    let cwd = native_path(meta["cwd"].as_str()?);
    if cwd.is_empty() {
        return None;
    }
    Some(AiSession {
        id: format!("codex:{id}"),
        rollout: Some(path.to_owned()),
        cwd,
        work_dirs: Vec::new(),
        title: String::new(),
        last_prompt: None,
        git_branch: meta["git"]["branch"].as_str().map(str::to_owned),
        last_activity,
    })
}

pub(crate) fn turn_cwd(v: &Value) -> Option<String> {
    if v["type"] != "turn_context" {
        return None;
    }
    let cwd = v["payload"]["cwd"].as_str()?;
    (!cwd.trim().is_empty()).then(|| native_path(cwd))
}

/// Nur relevante Zeilen dekodieren. Insbesondere Werkzeugausgaben können
/// sehr groß sein. Auch Prompts über eine Stichprobengrenze hinweg zählen.
fn read_turns(
    mut reader: impl BufRead,
    session: &mut AiSession,
    first_only: bool,
) -> io::Result<()> {
    let mut messages = CodexMessages::default();
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        let Ok(raw) = std::str::from_utf8(&line) else {
            continue;
        };
        if ![
            r#""turn_context""#,
            r#""user""#,
            r#""user_message""#,
            r#""UserMessage""#,
            r#""turn_started""#,
            r#""task_started""#,
        ]
        .iter()
        .any(|key| raw.contains(key))
        {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(raw) else {
            continue;
        };
        if !first_only {
            if let Some(cwd) = turn_cwd(&v) {
                session.work_dirs = vec![cwd];
            }
        }
        messages.visit(&v, |role, text| {
            if role != PreviewRole::User {
                return;
            }
            if session.title.is_empty() {
                session.title = text.to_owned();
            }
            if !first_only {
                session.last_prompt = Some(crate::text::snippet(text, MAX_CHARS));
            }
        });
        if first_only && !session.title.is_empty() {
            return Ok(());
        }
    }
}

// len zählt JSONL-Bytes, auch bei komprimierten Vorfahren.
fn parse(path: &Path, modified: SystemTime, len: u64) -> io::Result<Option<Rollout>> {
    let file = File::open(path)?;
    if is_compressed(path) {
        let mut reader = BufReader::new(zstd::Decoder::new(file)?.take(len));
        let Some(mut rollout) = read_meta(&mut reader, path, modified)? else {
            return Ok(None);
        };
        read_turns(reader, &mut rollout.session, false)?;
        return Ok(Some(rollout));
    }

    let mut reader = BufReader::new(file);
    let Some(mut rollout) = read_meta(&mut reader.by_ref().take(len), path, modified)? else {
        return Ok(None);
    };
    let session = &mut rollout.session;
    let start = reader.stream_position()?;
    // Bei langen Rollouts das Fenster am Ende vergrößern, bis es den
    // letzten Turn enthält. Dann vorne nur bis zur ersten Frage lesen.
    let remaining = len.saturating_sub(start);
    let mut window = TAIL_BYTES;
    let mut have_last_turn = false;
    while remaining.saturating_sub(HEAD_BYTES) > window {
        reader.seek(SeekFrom::Start(len - window))?;
        let mut tail = reader.by_ref().take(window);
        tail.skip_until(b'\n')?;
        read_turns(tail, session, false)?;
        session.title.clear();
        if session.last_prompt.is_some() && !session.work_dirs.is_empty() {
            have_last_turn = true;
            break;
        }
        window = window.saturating_mul(4);
    }
    reader.seek(SeekFrom::Start(start))?;
    read_turns(reader.take(remaining), session, have_last_turn)?;
    Ok(Some(rollout))
}

impl Cached {
    fn prefix(&mut self, path: &Path, end: u64) -> Option<&(Rollout, Vec<PreviewItem>)> {
        use std::collections::hash_map::Entry;
        Some(match self.prefixes.entry(end) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => {
                let rollout = parse(path, self.modified, end).ok()??;
                let items = read_preview_until(path, PREVIEW_ITEMS, end).ok()?;
                e.insert((rollout, items))
            }
        })
    }
}

/// Die Kette rückwärts verfolgen. Der älteste Prompt liefert den Titel,
/// der jüngste Prompt und turn_context haben jeweils Vorrang.
fn inherit(
    rollout: &mut Rollout,
    versions: &HashMap<String, PathBuf>,
    cache: &mut CodexCache,
    logs: &mut Vec<LogPart>,
) -> Vec<PreviewItem> {
    let mut preview = Vec::new();
    let mut seen = HashSet::new();
    let session = &mut rollout.session;
    while let Some(base) = rollout.base.take() {
        let Some(path) = versions.get(&base.thread_id) else {
            break;
        };
        if session.rollout.as_ref() == Some(path) || !seen.insert(path) {
            break;
        }
        let Some((prefix, items)) = cache
            .0
            .get_mut(path)
            .and_then(|source| source.prefix(path, base.end_byte_offset))
        else {
            break;
        };
        let prior = &prefix.session;
        // Reverts behalten die Thread-ID. Ein Fork übernimmt zwar den
        // Kontext, die Aktivitäten gehören aber zum ursprünglichen Thread.
        if prior.id == session.id {
            logs.push(LogPart {
                path: path.clone(),
                end: Some(base.end_byte_offset),
                recorded_branch: prior.git_branch.clone(),
            });
        }
        if !prior.title.is_empty() {
            session.title.clone_from(&prior.title);
        }
        if session.last_prompt.is_none() {
            session.last_prompt.clone_from(&prior.last_prompt);
        }
        if session.work_dirs.is_empty() {
            session.work_dirs.clone_from(&prior.work_dirs);
        }
        prepend_history(&mut preview, items);
        rollout.base.clone_from(&prefix.base);
    }
    preview
}

/// Dateien und Titel unabhängig cachen: Umbenennen ändert nur den Index.
/// Keine Zeitstempel als Hinweis auf ein noch laufendes Terminal deuten.
pub fn merge(home: &Path, repos: &[RepoInfo], cache: &mut CodexCache, scan: &mut SessionScan) {
    let titles = titles(home);
    let mut old = std::mem::take(&mut cache.0);
    for file in rollout_files(home) {
        let path = file.path();
        let Ok(meta) = file.metadata() else { continue };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        let len = meta.len();
        let entry = if let Some(cached) = old
            .remove(path)
            .filter(|c| c.modified == modified && c.len == len)
        {
            cached
        } else {
            // Lesefehler beim nächsten Scan auch bei gleichem Zeitstempel
            // und gleicher Größe erneut versuchen.
            let decoded_len = if is_compressed(path) { u64::MAX } else { len };
            let Ok(rollout) = parse(path, modified, decoded_len) else {
                continue;
            };
            Cached {
                modified,
                len,
                rollout,
                prefixes: HashMap::new(),
            }
        };
        cache.0.insert(path.to_owned(), entry);
    }

    let mut latest = HashMap::new();
    let mut versions = HashMap::new();
    for (path, entry) in &cache.0 {
        let Some(rollout) = &entry.rollout else {
            continue;
        };
        let version = rollout_name(path).map(|name| name.version);
        if let Some((_, id)) = version {
            if !is_compressed(path) || !versions.contains_key(id) {
                versions.insert(id.to_owned(), path.clone());
            }
        }
        // Erst die Version wählen, nur innerhalb derselben Version die
        // vom Writer fortschreibbare, unkomprimierte Datei bevorzugen.
        let priority = (version, !is_compressed(path), entry.modified, path);
        let id = &rollout.session.id;
        if latest.get(id).is_none_or(|(prev, _)| priority > *prev) {
            latest.insert(id, (priority, rollout));
        }
    }
    let latest: Vec<_> = latest.into_values().map(|(_, r)| r.clone()).collect();
    let mut sessions = Vec::with_capacity(latest.len());
    for mut rollout in latest {
        let mut logs = Vec::new();
        if rollout.base.is_some() {
            let history = inherit(&mut rollout, &versions, cache, &mut logs);
            scan.codex_history
                .insert(rollout.session.id.clone(), history);
        }
        let mut s = rollout.session;
        let (title, limit) = match titles.get(&s.id) {
            Some(name) => (name, 240),
            None if s.title.is_empty() => continue,
            None => (&s.title, MAX_CHARS),
        };
        let display = crate::text::snippet(title, limit);
        if display != *title {
            scan.full_titles.insert(s.id.clone(), title.as_str().into());
        }
        s.title = display;
        if s.last_prompt.as_ref() == Some(&s.title) {
            s.last_prompt = None;
        }
        if let Some(path) = &s.rollout {
            logs.reverse();
            logs.push(LogPart::whole(path.clone(), s.git_branch.clone()));
            scan.logs.insert(s.id.clone(), logs);
        }
        // Auch außerhalb eines Repos können interaktive Sessions offen sein.
        scan.all.insert(s.id.clone(), s.clone());
        sessions.push(s);
    }
    let targets = session_targets(repos);
    scan.matcher = crate::claude_sessions::RepoMatcher::new(&targets);
    let entries = assign_to_repos(sessions, &targets, |p| Path::new(p).is_dir());
    scan.entries.extend(entries);
    scan.entries
        .sort_by_key(|e| std::cmp::Reverse(e.session.last_activity));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude_preview::parse_preview;
    use crate::claude_sessions::{resume_profile, session_matches_search};
    use serde_json::json;
    use std::fs;

    const ID: &str = "019b1122-aabb-7ccd-8eff-000011112222";

    fn message(role: &str, text: &str) -> String {
        json!({"type":"response_item","payload":{"type":"message","role":role,"content":[{"type":"input_text","text":text}]}}).to_string()
    }

    fn completed(kind: &str, content: Value) -> String {
        json!({"type":"event_msg","payload":{"type":"item_completed","item":{
            "type":kind, "content":content
        }}})
        .to_string()
    }

    #[test]
    fn completed_messages_pair_with_events_and_responses_in_each_turn() {
        let user = completed("UserMessage", json!([{"type":"text","text":"Hello"}]));
        let agent = completed("AgentMessage", json!([{"type":"Text","text":"Hi"}]));
        let raw = [
            user.clone(),
            message("user", "Hello"),
            json!({"type":"event_msg","payload":{"type":"user_message","message":"Hello"}})
                .to_string(),
            message("assistant", "Hi"),
            agent.clone(),
            agent,
            completed("Reasoning", json!("internal")),
            json!({"type":"event_msg","payload":{"type":"turn_started"}}).to_string(),
            user,
            completed("AgentMessage", json!("Done")),
        ]
        .join("\n");
        let items = parse_preview(raw.as_bytes(), false, 10);
        assert_eq!(
            items
                .iter()
                .map(|i| (i.role, i.text.as_str()))
                .collect::<Vec<_>>(),
            [
                (PreviewRole::User, "Hello"),
                (PreviewRole::Assistant, "Hi"),
                (PreviewRole::Assistant, "Hi"),
                (PreviewRole::User, "Hello"),
                (PreviewRole::Assistant, "Done"),
            ]
        );
    }

    #[test]
    fn middle_prompt_and_last_turn_select_the_active_worktree() {
        use crate::claude_live::build_open;
        use crate::codex_live::{Snapshot, Targets};
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("sessions");
        let locks = home.path().join("thread-writer-locks");
        let start = home.path().join("main");
        let wt = home.path().join("wt");
        for path in [&dir, &locks, &start, &wt] {
            fs::create_dir(path).unwrap();
        }
        let lock = File::create(locks.join(format!("{ID}.lock"))).unwrap();
        lock.lock().unwrap();
        fs::write(wt.join(".git"), "gitdir: ../main/.git/worktrees/wt").unwrap();
        let mut repo = RepoInfo::new(start.clone(), "main".into(), false, false);
        repo.worktrees.push(crate::git::WorktreeHead {
            path: wt.clone(),
            branch: Some("fix".into()),
        });
        let raw = [
            json!({"type":"session_meta","payload":{"id":ID,"cwd":start}}).to_string(),
            json!({"type":"turn_context","payload":{"cwd":start}}).to_string(),
            message("developer", &"x".repeat(HEAD_BYTES as usize)),
            completed("UserMessage", json!([{"type":"text","text":"First"}])),
            json!({"type":"turn_context","payload":{"cwd":wt}}).to_string(),
            completed("UserMessage", json!("Last")),
            message("assistant", &"y".repeat(TAIL_BYTES as usize)),
        ]
        .join("\n");
        let repos = [repo];
        for name in ["rollout.jsonl", "rollout.jsonl.zst"] {
            let path = dir.join(name);
            if is_compressed(&path) {
                fs::write(&path, zstd::encode_all(raw.as_bytes(), 1).unwrap()).unwrap();
            } else {
                fs::write(&path, &raw).unwrap();
            }
            let mut scan = SessionScan::default();
            merge(home.path(), &repos, &mut CodexCache::default(), &mut scan);
            let e = &scan.entries[0];
            assert_eq!(e.session.title, "First");
            assert_eq!(e.session.last_prompt.as_deref(), Some("Last"));
            assert_eq!(Path::new(&e.session.cwd), start);
            assert!(e.is_worktree);
            assert_eq!(e.session.git_branch.as_deref(), Some("fix"));
            let snapshot = Snapshot::default()
                .poll(home.path(), &Targets::from_scan(&scan))
                .unwrap();
            let open = build_open(&snapshot.live, &scan);
            assert_eq!(Path::new(&open[0].live.cwd), wt);
            assert_eq!(open[0].work_dir(), wt);
            let mut live = snapshot.live;
            live[0].cwd = start.to_string_lossy().into_owned();
            let pending = build_open(&live, &scan);
            assert_eq!(pending[0].work_dir(), start);
            assert!(pending[0].branch.is_none());
            fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn open_session_in_worktree_parent_is_visible_only_while_locked() {
        use crate::claude_live::{build_open, LiveStatus};
        use crate::codex_live::{Snapshot, Targets};
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("sessions");
        let locks = home.path().join("thread-writer-locks");
        let parent = home.path().join("worktrees");
        let wt = parent.join("app-SW-123");
        for path in [&dir, &locks, &wt] {
            fs::create_dir_all(path).unwrap();
        }
        let lock = File::create(locks.join(format!("{ID}.lock"))).unwrap();
        let path = dir.join("rollout.jsonl");
        let meta = json!({"type":"session_meta","payload":{
            "id":ID,"cwd":parent,"source":"vscode","thread_source":"user"}});
        let turn = json!({"type":"turn_context","payload":{"cwd":parent}});
        let done = json!({"type":"event_msg","payload":{"type":"task_complete"}});
        fs::write(&path, format!("{meta}\n{turn}\n{done}\n")).unwrap();
        let title = "Erstelle Worktree für SW-123";
        fs::write(
            home.path().join("session_index.jsonl"),
            json!({"id":ID,"thread_name":title}).to_string(),
        )
        .unwrap();
        let repos = [RepoInfo::new(wt, "fix".into(), false, false)];
        let mut scan = SessionScan::default();
        merge(home.path(), &repos, &mut CodexCache::default(), &mut scan);
        assert!(scan.entries.is_empty());
        let targets = Targets::from_scan(&scan);
        let poll = |s: &Snapshot| s.poll(home.path(), &targets).unwrap();
        let before = poll(&Snapshot::default());
        assert!(before.live.is_empty());
        lock.lock().unwrap();
        let opened = poll(&before);
        let open = build_open(&opened.live, &scan);
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].title, title);
        assert_eq!(open[0].live.status, LiveStatus::Idle);
        assert_eq!(open[0].work_dir(), parent);
        assert!(open[0].repo_path.is_none());
        assert_eq!(
            scan.preview_path(&open[0].live.session_id),
            Some(path.as_path())
        );
        assert!(opened.discovery_key().is_none());
        drop(lock);
        assert!(poll(&opened).live.is_empty());
    }

    #[test]
    fn held_session_survives_removal_of_the_original_worktree() {
        use crate::codex_live::{Snapshot, Targets};
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("sessions");
        let locks = home.path().join("thread-writer-locks");
        let repo = home.path().join("main");
        let current = repo.join("src");
        fs::create_dir(&dir).unwrap();
        fs::create_dir(&locks).unwrap();
        fs::create_dir_all(&current).unwrap();
        let lock = File::create(locks.join(format!("{ID}.lock"))).unwrap();
        lock.lock().unwrap();
        let meta = json!({"type":"session_meta","payload":{
            "id":ID,"cwd":home.path().join("gone"),"git":{"branch":"gone"}}});
        let turn = json!({"type":"turn_context","payload":{"cwd":current}});
        fs::write(
            dir.join("rollout.jsonl"),
            format!("{meta}\n{turn}\n{}\n", message("user", "Next")),
        )
        .unwrap();
        let repos = [RepoInfo::new(repo.clone(), "main".into(), false, false)];
        let mut scan = SessionScan::default();
        merge(home.path(), &repos, &mut CodexCache::default(), &mut scan);
        assert_eq!(scan.entries[0].repo_path, repo);
        assert_eq!(Path::new(&scan.entries[0].session.cwd), current);
        assert_eq!(scan.entries[0].session.git_branch.as_deref(), Some("main"));
        let snapshot = Snapshot::default()
            .poll(home.path(), &Targets::from_scan(&scan))
            .unwrap();
        assert_eq!(Path::new(&snapshot.live[0].cwd), current);
        assert!(snapshot.discovery_key().is_none());
    }

    #[test]
    fn deleted_last_worktree_falls_back_to_start_for_resume_and_live_updates() {
        use crate::codex_live::{Snapshot, Targets};
        use std::io::Write;
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("sessions");
        let locks = home.path().join("thread-writer-locks");
        let repo = home.path().join("main");
        let wt = home.path().join("wt");
        for path in [&dir, &locks, &repo, &wt] {
            fs::create_dir(path).unwrap();
        }
        let lock = File::create(locks.join(format!("{ID}.lock"))).unwrap();
        lock.lock().unwrap();
        let mut file = File::create(dir.join("rollout.jsonl")).unwrap();
        let meta = json!({"type":"session_meta","payload":{"id":ID,"cwd":repo}});
        let turn = json!({"type":"turn_context","payload":{"cwd":wt}});
        writeln!(file, "{meta}\n{turn}\n{}", message("user", "First")).unwrap();
        let repos = [RepoInfo::new(repo.clone(), "main".into(), false, false)];
        let mut cache = CodexCache::default();
        let mut scan = || {
            let mut scan = SessionScan::default();
            merge(home.path(), &repos, &mut cache, &mut scan);
            scan
        };
        // Ein Ordner außerhalb der konfigurierten Repos hat keinen Verlaufseintrag.
        assert!(scan().entries.is_empty());
        fs::remove_dir(&wt).unwrap();
        let found = scan();
        assert_eq!(found.entries[0].repo_path, repo);
        assert_eq!(Path::new(&found.entries[0].session.cwd), repo);
        let targets = Targets::from_scan(&found);
        let poll = |s: &Snapshot| s.poll(home.path(), &targets).unwrap();
        let opened = poll(&Snapshot::default());
        assert_eq!(Path::new(&opened.live[0].cwd), repo);
        assert!(opened.discovery_key().is_none());

        writeln!(file, "{}", message("user", "Follow-up")).unwrap();
        let updated = poll(&opened);
        assert!(updated.changed(&opened));
        assert!(!poll(&updated).changed(&updated));
        let notification = "<subagent_notification>{}</subagent_notification>";
        writeln!(file, "{}", message("user", notification)).unwrap();
        assert!(!poll(&updated).changed(&updated));
        let refreshed = scan();
        let entry = &refreshed.entries[0];
        assert_eq!(entry.session.last_prompt.as_deref(), Some("Follow-up"));
        assert!(session_matches_search(entry, "Follow-up"));
        assert!(!session_matches_search(entry, "subagent_notification"));
    }

    #[test]
    fn revert_selects_by_filename_time_then_rollout_id_before_compression() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("sessions");
        fs::create_dir(&dir).unwrap();
        let repos = [RepoInfo::new(
            home.path().to_owned(),
            "main".into(),
            false,
            false,
        )];
        let write = |name: &str, title: &str| {
            let path = dir.join(name);
            let meta = json!({"type":"session_meta","payload":{"id":ID,"cwd":home.path()}});
            let raw = format!("{meta}\n{}", message("user", title));
            let bytes = if is_compressed(&path) {
                zstd::encode_all(raw.as_bytes(), 1).unwrap()
            } else {
                raw.into_bytes()
            };
            fs::write(&path, bytes).unwrap();
            File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(SystemTime::UNIX_EPOCH)
                .unwrap();
            path
        };
        let older = "019b1122-aabb-7ccd-8eff-000011112223";
        let newer = "019b1122-aabb-7ccd-8eff-000011112224";
        let prefix = format!("rollout-2026-12-17T10-00-00-{ID}");
        write(&format!("{prefix}.jsonl"), "original");
        write(&format!("{prefix}_{older}.jsonl"), "first");
        let compressed = write(&format!("{prefix}_{newer}.jsonl.zst"), "second");
        let mut cache = CodexCache::default();
        let mut check = |path: &Path, title: &str| {
            let mut scan = SessionScan::default();
            merge(home.path(), &repos, &mut cache, &mut scan);
            assert_eq!(scan.entries.len(), 1);
            let s = &scan.entries[0].session;
            assert_eq!(s.rollout.as_deref(), Some(path));
            assert_eq!(s.title, title);
        };
        check(&compressed, "second");
        let plain = write(&format!("{prefix}_{newer}.jsonl"), "active");
        check(&plain, "active");
        // Der Zeitstempel hat auch vor einer größeren Rollout-ID Vorrang.
        let later = write(
            &format!(
                "rollout-2026-12-17T10-00-01-{ID}_019b1122-aabb-7ccd-8eff-000011112220.jsonl.zst"
            ),
            "later",
        );
        check(&later, "later");
    }

    #[test]
    fn media_markers_are_neither_prompts_nor_preview_text() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("rollout.jsonl");
        let meta = json!({"type":"session_meta","payload":{"id":ID,"cwd":temp.path()}});
        let input = |text: &str| json!({"type":"input_text","text":text});
        let user = json!({"type":"response_item","payload":{"role":"user","type":"message","content":[
            input("<image>"), {"type":"input_image"}, input("</image>"),
            input("First"), input("<image name=[Image #2] path=\"x.png\">"),
            {"type":"input_image"}, input("</image>"),
            input("<audio>"), {"type":"input_audio"}, input("</audio>"),
            input("<image> erklären"), input("<audio name=[Audio #2] path=\"x.wav\">"),
            {"type":"input_audio"}, input("</audio>")
        ]}});
        let raw = format!("{meta}\n{user}\n");
        fs::write(&path, &raw).unwrap();
        let session = parse(&path, SystemTime::now(), raw.len() as u64)
            .unwrap()
            .unwrap()
            .session;
        assert_eq!(session.title, "First");
        assert_eq!(session.last_prompt.as_deref(), Some("<image> erklären"));
        let preview = parse_preview(raw.as_bytes(), false, 10);
        assert_eq!(
            preview.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(),
            ["First", "<image> erklären"]
        );
    }

    #[test]
    fn failed_decode_is_retried_with_identical_size_and_mtime() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("sessions");
        fs::create_dir(&dir).unwrap();
        let path = dir.join("rollout.jsonl.zst");
        let raw = format!(
            "{}\n{}",
            json!({"type":"session_meta","payload":{"id":ID,"cwd":home.path()}}),
            message("user", "Recovered")
        );
        let data = zstd::encode_all(raw.as_bytes(), 1).unwrap();
        fs::write(&path, vec![0; data.len()]).unwrap();
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        let repos = [RepoInfo::new(
            home.path().to_owned(),
            "main".into(),
            false,
            false,
        )];
        let mut cache = CodexCache::default();
        let mut scan = SessionScan::default();
        merge(home.path(), &repos, &mut cache, &mut scan);
        assert!(scan.entries.is_empty() && cache.0.is_empty());
        fs::write(&path, data).unwrap();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        merge(home.path(), &repos, &mut cache, &mut scan);
        assert_eq!(scan.entries[0].session.title, "Recovered");
    }

    #[test]
    fn rollout_worktree_index_and_cache_without_claude() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let dir = home.join("sessions/2026/12/17");
        let wt = home.join("wt");
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(wt.join("src")).unwrap();
        fs::write(wt.join(".git"), "gitdir: ../main/.git/worktrees/wt").unwrap();
        let mut repo = RepoInfo::new(home.join("main"), "main".into(), false, false);
        repo.worktrees.push(crate::git::WorktreeHead {
            path: wt.clone(),
            branch: Some("fix".into()),
        });
        let path = dir.join("rollout-sample.jsonl");
        let meta = json!({"type":"session_meta","payload":{"cwd":wt.join("src"),"id":ID,"git":{"branch":"fix"}}});
        fs::write(
            &path,
            [
                meta.to_string(),
                message("developer", "internal"),
                message("user", "<environment_context>test"),
                message(
                    "user",
                    "<subagent_notification>internal</subagent_notification>",
                ),
                message("user", "First question"),
                message("assistant", "answer"),
                message("user", "Next question"),
                message(
                    "user",
                    "<subagent_notification>internal</subagent_notification>",
                ),
                "{".into(),
            ]
            .join("\n"),
        )
        .unwrap();
        let mut cache = CodexCache::default();
        let mut scan = SessionScan::default();
        let repos = [repo];
        merge(home, &repos, &mut cache, &mut scan);
        assert_eq!(scan.entries.len(), 1);
        let entry = &scan.entries[0];
        assert_eq!(entry.repo_path, wt);
        assert!(entry.is_worktree);
        assert!(session_matches_search(entry, "Codex fix next"));
        assert_eq!(entry.session.title, "First question");
        assert_eq!(entry.session.rollout.as_ref(), Some(&path));
        let preview = parse_preview(&fs::read(&path).unwrap(), false, 8);
        assert_eq!(
            preview.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(),
            ["First question", "answer", "Next question"]
        );
        assert_eq!(entry.session.id, format!("codex:{ID}"));
        let mut other = entry.clone();
        other.session.id = ID.into();
        other.session.last_activity = 1;
        fs::write(
            home.join("session_index.jsonl"),
            format!(
                "{}\n{}\n{{",
                json!({"id":ID,"thread_name":"Old"}),
                json!({"id":ID,"thread_name":"Renamed"})
            ),
        )
        .unwrap();
        scan.entries = vec![other];
        merge(home, &repos, &mut cache, &mut scan);
        assert_eq!(scan.entries.len(), 2);
        assert_eq!(scan.entries[0].session.title, "Renamed");
        assert_eq!(scan.entries[1].session.id, ID);
        fs::remove_file(path).unwrap();
        let mut scan = SessionScan::default();
        merge(home, &repos, &mut cache, &mut scan);
        assert!(scan.entries.is_empty() && cache.0.is_empty());
    }

    #[test]
    fn large_meta_is_independent_of_prompt_sample_and_index() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("sessions");
        fs::create_dir(&dir).unwrap();
        let path = dir.join("rollout.jsonl");
        let repos = [RepoInfo::new(
            home.path().to_owned(),
            "main".into(),
            false,
            false,
        )];
        let meta = json!({"type":"session_meta","payload":{
            "id":ID, "cwd":home.path(), "dynamic_tools":[{"description":"x".repeat(400_000)}]
        }});
        fs::write(
            &path,
            format!("{meta}\n{}", message("user", "First prompt")),
        )
        .unwrap();
        let mut scan = SessionScan::default();
        let mut cache = CodexCache::default();
        merge(home.path(), &repos, &mut cache, &mut scan);
        assert_eq!(scan.entries[0].session.title, "First prompt");

        fs::write(&path, format!("{meta}\n")).unwrap();
        fs::write(
            home.path().join("session_index.jsonl"),
            json!({"id":ID,"thread_name":"Indexed"}).to_string(),
        )
        .unwrap();
        let mut scan = SessionScan::default();
        merge(home.path(), &repos, &mut cache, &mut scan);
        assert_eq!(scan.entries[0].session.title, "Indexed");
    }

    #[test]
    fn compressed_history_and_preview_survive_representation_changes() {
        use crate::claude_preview::read_preview;
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("sessions");
        fs::create_dir(&dir).unwrap();
        let plain = dir.join("rollout.jsonl");
        let compressed = dir.join("rollout.jsonl.zst");
        let repos = [RepoInfo::new(
            home.path().to_owned(),
            "main".into(),
            false,
            false,
        )];
        let raw = [
            json!({"type":"session_meta","payload":{"id":ID,"cwd":home.path()}}).to_string(),
            message("user", "First"),
            message("developer", &"x".repeat(700_000)),
            json!({"type":"turn_context","payload":{"cwd":home.path()}}).to_string(),
            message("user", "Last"),
            message("assistant", "Done"),
        ]
        .join("\n");
        fs::write(&plain, &raw).unwrap();
        let mut cache = CodexCache::default();
        let mut check = |expected: &Path| {
            let mut scan = SessionScan::default();
            merge(home.path(), &repos, &mut cache, &mut scan);
            assert_eq!(scan.entries.len(), 1);
            let session = &scan.entries[0].session;
            assert_eq!(session.id, format!("codex:{ID}"));
            assert_eq!(session.title, "First");
            assert_eq!(session.last_prompt.as_deref(), Some("Last"));
            assert_eq!(session.rollout.as_deref(), Some(expected));
            let preview = read_preview(expected, 8).unwrap();
            assert_eq!(
                preview.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(),
                ["Last", "Done"]
            );
        };
        check(&plain);
        fs::write(&compressed, zstd::encode_all(raw.as_bytes(), 1).unwrap()).unwrap();
        check(&plain);
        fs::remove_file(&plain).unwrap();
        check(&compressed);
        fs::write(&plain, raw).unwrap();
        check(&plain);
    }

    #[test]
    fn preview_pairs_messages_without_losing_tools_or_event_only_text() {
        let event = |text: &str| {
            json!({"type":"event_msg","payload":{"type":"agent_message","message":text}})
                .to_string()
        };
        let tool =
            json!({"type":"response_item","payload":{"type":"function_call","name":"read_file"}})
                .to_string();
        let raw = [
            event("Working"),
            tool.clone(),
            tool,
            message("assistant", "Working"),
            message("assistant", "Done"),
            event("Done"),
        ]
        .join("\n");
        let items = parse_preview(raw.as_bytes(), false, 8);
        assert_eq!(
            items.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(),
            ["Working", "read_file", "read_file", "Done"]
        );
        let raw = [
            message("user", "Start"),
            event("Repeat"),
            event("Repeat"),
            message("assistant", "Repeat"),
            json!({"type":"event_msg","payload":{"type":"task_started"}}).to_string(),
            message("assistant", "Repeat"),
            event("Only event"),
        ]
        .join("\n");
        let items = parse_preview(raw.as_bytes(), false, 8);
        assert_eq!(
            items.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(),
            ["Start", "Repeat", "Repeat", "Repeat", "Only event"]
        );
    }

    #[test]
    fn codex_omits_background_sources_and_invalid_ids() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.jsonl");
        for (id, source) in [
            (ID, json!({"subagent":{"thread_spawn":{}}})),
            (ID, json!("subagent")),
            (ID, json!("exec")),
            (ID, json!("mcp")),
            (ID, json!({"internal":"memory_consolidation"})),
            (ID, json!({"internal":"guardian"})),
            ("bad id", json!("cli")),
        ] {
            let meta = json!({"type":"session_meta","payload":{"cwd":temp.path(),"id":id,"source":source}});
            fs::write(&path, format!("{meta}\n{}", message("user", "prompt"))).unwrap();
            let file = fs::metadata(&path).unwrap();
            assert!(parse(&path, file.modified().unwrap(), file.len())
                .unwrap()
                .is_none());
        }
        for source in [
            json!("cli"),
            json!("vscode"),
            json!({"custom":"atlas"}),
            json!({"custom":"chatgpt"}),
        ] {
            let mut meta = json!({"cwd":temp.path(),"id":ID,"source":source});
            assert!(from_meta(&meta, &path, SystemTime::now()).is_some());
            for kind in ["subagent", "guardian_review", "memory_consolidation"] {
                meta["thread_source"] = json!(kind);
                assert!(from_meta(&meta, &path, SystemTime::now()).is_none());
            }
        }
    }

    #[test]
    fn preview_supports_events_and_messages_without_duplicates() {
        let event = json!({"type":"event_msg","payload":{"type":"user_message","message":"Hello"}});
        assert_eq!(
            parse_preview(event.to_string().as_bytes(), false, 8)[0].text,
            "Hello"
        );
        let raw = format!(
            "{event}\n{}\n{}\n{}",
            message("user", "Hello"),
            message("assistant", "Hi"),
            json!({"type":"response_item","payload":{"type":"function_call","name":"read_file"}})
        );
        let items = parse_preview(raw.as_bytes(), false, 8);
        assert_eq!(items.len(), 3);
        assert_eq!(items[1].role, PreviewRole::Assistant);
        assert_eq!(items[2].role, PreviewRole::Tool);
    }

    #[test]
    fn resume_uses_codex_profile_and_unprefixed_id() {
        let key = format!("codex:{ID}");
        let mut profile = resume_profile(None, &key);
        assert_eq!(profile.program, "codex");
        assert_eq!(profile.args, ["resume", ID]);
        profile.args.clear();
        profile.command = Some("custom-codex".to_owned());
        assert_eq!(
            resume_profile(Some(&profile), &key).command,
            Some(format!("custom-codex resume {ID}"))
        );
    }
}
