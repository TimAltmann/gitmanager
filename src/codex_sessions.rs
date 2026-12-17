//! Lokale Codex-Rollouts. Der optionale Namensindex enthält keine
//! Projektpfade. Maßgeblich für die Zuordnung ist session_meta.cwd.
use crate::claude_preview::{parse_preview, PreviewRole};
use crate::claude_sessions::{
    assign_to_repos, native_path, read_session_parts, session_targets, AiSession, SessionScan,
};
use crate::git::RepoInfo;
use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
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
    session: Option<AiSession>,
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
                    titles.insert(format!("codex:{id}"), crate::text::snippet(name, 240));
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

fn parse(path: &Path) -> Option<AiSession> {
    let (head, tail, last_activity) = read_session_parts(path)?;
    let v = head
        .split(|&b| b == b'\n')
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .find(|v| v["type"] == "session_meta")?;
    let meta = &v["payload"];
    if meta["source"].get("subagent").is_some()
        || meta["source"] == "subagent"
        || meta["thread_source"] == "subagent"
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
    let mut prompts = parse_preview(&head, false, usize::MAX)
        .into_iter()
        .chain(parse_preview(&tail, true, usize::MAX))
        .filter(|item| item.role == PreviewRole::User)
        .map(|item| item.text);
    let title = prompts.next().unwrap_or_default();
    let last_prompt = prompts
        .next_back()
        .or_else(|| (!title.is_empty()).then(|| title.clone()));
    Some(AiSession {
        id: format!("codex:{id}"),
        rollout: Some(path.to_owned()),
        cwd,
        work_dirs: Vec::new(),
        title,
        last_prompt,
        git_branch: meta["git"]["branch"].as_str().map(str::to_owned),
        last_activity,
    })
}

/// Dateien und Titel unabhängig cachen: Umbenennen ändert nur den Index.
/// Keine Zeitstempel als Hinweis auf ein noch laufendes Terminal deuten.
pub fn merge(home: &Path, repos: &[RepoInfo], cache: &mut CodexCache, scan: &mut SessionScan) {
    let titles = titles(home);
    let mut old = std::mem::take(&mut cache.0);
    let mut sessions = HashMap::<String, AiSession>::new();
    for file in walkdir::WalkDir::new(home.join("sessions"))
        .max_depth(4)
        .into_iter()
        .flatten()
    {
        let path = file.path();
        if !file.file_type().is_file() || path.extension().is_none_or(|s| s != "jsonl") {
            continue;
        }
        let Ok(meta) = file.metadata() else { continue };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        let len = meta.len();
        let entry = old
            .remove(path)
            .filter(|c| c.modified == modified && c.len == len)
            .unwrap_or_else(|| Cached {
                modified,
                len,
                session: parse(path),
            });
        let session = entry.session.clone();
        cache.0.insert(path.to_owned(), entry);
        let Some(mut s) = session else { continue };
        if let Some(title) = titles.get(&s.id) {
            s.title.clone_from(title);
        }
        if s.title.is_empty() {
            continue;
        }
        if s.last_prompt.as_ref() == Some(&s.title) {
            s.last_prompt = None;
        }
        if sessions
            .get(&s.id)
            .is_none_or(|prev| prev.last_activity < s.last_activity)
        {
            sessions.insert(s.id.clone(), s);
        }
    }
    let entries = assign_to_repos(
        sessions.into_values().collect(),
        &session_targets(repos),
        |p| Path::new(p).is_dir(),
    );
    scan.entries.extend(entries);
    scan.entries
        .sort_by_key(|e| std::cmp::Reverse(e.session.last_activity));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude_sessions::{resume_profile, session_matches_search};
    use serde_json::json;
    use std::fs;

    const ID: &str = "019b1122-aabb-7ccd-8eff-000011112222";

    fn message(role: &str, text: &str) -> String {
        json!({"type":"response_item","payload":{"type":"message","role":role,"content":[{"type":"input_text","text":text}]}}).to_string()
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
                message("user", "First question"),
                message("assistant", "answer"),
                message("user", "Next question"),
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
    fn codex_omits_subagents_and_invalid_ids() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.jsonl");
        for (id, source) in [
            (ID, json!({"subagent":{"thread_spawn":{}}})),
            ("bad id", json!("cli")),
        ] {
            let meta = json!({"type":"session_meta","payload":{"cwd":temp.path(),"id":id,"source":source}});
            fs::write(&path, format!("{meta}\n{}", message("user", "prompt"))).unwrap();
            assert!(parse(&path).is_none());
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
