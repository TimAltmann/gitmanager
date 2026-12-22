//! Tagesjournal aus den tatsächlichen Ereignissen der zugeordneten Sessions.
//! Kein Rückschluss von Dateizeiten oder einer offenen Sperre auf Arbeitszeit.

use crate::claude_sessions::{Provider, RepoMatcher, SessionScan};
use crate::codex_sessions::is_compressed;
use crate::gitlab::time::parse_rfc3339;
use chrono::{DateTime, FixedOffset, Local, NaiveDate, TimeZone};
use regex::Regex;
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

pub fn ticket_regex(pattern: &str) -> Result<Option<Regex>, regex::Error> {
    if pattern.trim().is_empty() {
        return Ok(None);
    }
    regex::RegexBuilder::new(pattern)
        .size_limit(1024 * 1024)
        .build()
        .map(Some)
}

/// Präfixe von Standards und Versionen, die wie Ticketnummern aussehen
/// (`UTF-8`, `SHA-256`, `ISO-8601`, `GPT-4`).
const NOT_TICKETS: &[&str] = &[
    "AES", "ECMA", "GPT", "HTTP", "IEC", "IEEE", "ISO", "MD", "RFC", "RSA", "SHA", "SSL", "TLS",
    "UCS", "UTF",
];

fn looks_like_standard(found: &str) -> bool {
    found
        .split_once('-')
        .is_some_and(|(prefix, _)| NOT_TICKETS.contains(&prefix))
}

/// Bei einem Branch-Treffer auch den passenden Namen für die Anzeige liefern.
fn ticket_and_branch<'a>(
    regex: Option<&Regex>,
    title: &'a str,
    branches: impl IntoIterator<Item = &'a str>,
    repo_name: Option<&'a str>,
) -> (Option<&'a str>, Option<&'a str>) {
    let Some(regex) = regex else {
        return (None, None);
    };
    let find = |text: &'a str| {
        regex
            .find_iter(text)
            .find(|m| !m.is_empty() && !looks_like_standard(m.as_str()))
            .map(|m| m.as_str())
    };
    if let Some(key) = find(title) {
        return (Some(key), None);
    }
    for branch in branches {
        if let Some(key) = find(branch) {
            return (Some(key), Some(branch));
        }
    }
    (repo_name.and_then(find), None)
}

pub fn ticket<'a>(
    regex: Option<&Regex>,
    title: &'a str,
    branch: Option<&'a str>,
) -> Option<&'a str> {
    ticket_and_branch(regex, title, branch, None).0
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LogPart {
    pub path: PathBuf,
    /// Exklusive Bytegrenze eines geerbten Codex-Rollouts, nach dem Entpacken.
    pub end: Option<u64>,
    /// Branch aus den Metadaten dieses Rollouts, vor der Worktree-Zuordnung.
    pub recorded_branch: Option<String>,
}

impl LogPart {
    pub fn whole(path: PathBuf, recorded_branch: Option<String>) -> Self {
        Self {
            path,
            end: None,
            recorded_branch,
        }
    }
}

pub struct Sources {
    repos: RepoMatcher,
    sessions: Vec<Source>,
}

struct Source {
    full_title: Option<Arc<str>>,
    id: String,
    title: String,
    repo: String,
    session_branch: Option<String>,
    parts: Vec<LogPart>,
}

pub fn sources(scan: &SessionScan) -> Sources {
    let sessions = scan
        .entries
        .iter()
        .filter_map(|entry| {
            let s = &entry.session;
            Some(Source {
                full_title: scan.full_titles.get(&s.id).cloned(),
                id: s.id.clone(),
                title: s.title.clone(),
                repo: entry.repo_name.clone(),
                session_branch: s.git_branch.clone(),
                parts: scan.logs.get(&s.id)?.clone(),
            })
        })
        .collect();
    Sources {
        repos: scan.matcher.clone(),
        sessions,
    }
}

pub struct Entry {
    pub id: String,
    pub title: String,
    pub repo: String,
    pub branch: Option<String>,
    pub ticket: Option<String>,
    pub start: DateTime<FixedOffset>,
    pub end: DateTime<FixedOffset>,
}

impl Entry {
    pub fn same_topic(&self, other: &Self) -> bool {
        self.id == other.id || (self.ticket.is_some() && self.ticket == other.ticket)
    }

    pub fn times(&self) -> String {
        format!(
            "{}–{}",
            self.start.format("%H:%M"),
            self.end.format("%H:%M")
        )
    }
}

pub struct Journal {
    pub today: NaiveDate,
    pub days: BTreeMap<NaiveDate, Vec<Entry>>,
    pub unreadable: usize,
    pub invalid_pattern: bool,
}

#[derive(Clone)]
struct Span {
    cwd: Option<Arc<str>>,
    first: DateTime<FixedOffset>,
    last: DateTime<FixedOffset>,
    /// Pro Tag jeden Branch einmal, zuletzt genutzter am Ende.
    branches: Vec<String>,
}

type Days = BTreeMap<NaiveDate, Span>;

fn include(
    days: &mut Days,
    first: DateTime<FixedOffset>,
    last: DateTime<FixedOffset>,
    cwd: Option<Arc<str>>,
    branches: impl IntoIterator<Item = String>,
) {
    let span = days.entry(first.date_naive()).or_insert_with(|| Span {
        first,
        last,
        cwd: None,
        branches: Vec::new(),
    });
    span.first = span.first.min(first);
    if last >= span.last {
        span.last = last;
        if cwd.is_some() {
            span.cwd = cwd;
        }
        for branch in branches {
            if span.branches.last() != Some(&branch) {
                span.branches.retain(|b| b != &branch);
                span.branches.push(branch);
            }
        }
    }
}

// serde überspringt Inhalte und große Werkzeugausgaben ohne Value-Baum.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Event<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    timestamp: Option<&'a str>,
    cwd: Option<String>,
    payload: Option<Context>,
    git_branch: Option<String>,
    #[serde(default)]
    is_meta: bool,
    #[serde(default)]
    is_sidechain: bool,
}

#[derive(serde::Deserialize)]
struct Context {
    cwd: Option<String>,
}

/// Bisher ausgewerteter Teil eines Logs. Ein wachsendes Log wird ab
/// `consumed` mit dem dort gültigen Arbeitsordner weitergelesen.
#[derive(Default)]
struct Progress {
    /// Tage ohne den Branch aus den Rollout-Metadaten (kommt in `build`)
    days: Days,
    cwd: Option<Arc<str>>,
    /// Bytes bis zum Ende der letzten vollständigen Zeile
    consumed: u64,
}

#[cfg(test)]
fn activity(reader: impl BufRead, provider: Provider, zone: &impl TimeZone) -> io::Result<Days> {
    let mut progress = Progress::default();
    read_activity(reader, provider, zone, &mut progress)?;
    Ok(progress.days)
}

fn read_activity(
    mut reader: impl BufRead,
    provider: Provider,
    zone: &impl TimeZone,
    progress: &mut Progress,
) -> io::Result<()> {
    let Progress {
        days,
        cwd,
        consumed,
    } = progress;
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = reader.read_until(b'\n', &mut line)?;
        if read == 0 {
            return Ok(());
        }
        // Eine noch unvollständige letzte Zeile beim nächsten Mal erneut lesen.
        if line.ends_with(b"\n") {
            *consumed += read as u64;
        }
        let Ok(event) = serde_json::from_slice::<Event>(&line) else {
            continue;
        };
        if event.is_meta || event.is_sidechain {
            continue;
        }
        // Der Kontext gilt bis zum nächsten Wechsel, auch über Mitternacht.
        // Metadaten ohne Zeitstempel setzen nur den Startordner.
        let dir = match (provider, event.kind) {
            (Provider::Claude, "user" | "assistant" | "progress") => event.cwd,
            (Provider::Codex, "session_meta" | "turn_context") => event.payload.and_then(|p| p.cwd),
            (Provider::Codex, "event_msg" | "response_item") => None,
            _ => continue,
        };
        if let Some(dir) =
            dir.filter(|d| !d.trim().is_empty() && Some(d.as_str()) != cwd.as_deref())
        {
            *cwd = Some(dir.into());
        }
        if event.kind == "session_meta" {
            continue;
        }
        let Some(t) = event
            .timestamp
            .and_then(parse_rfc3339)
            .and_then(|ts| zone.timestamp_opt(ts, 0).single())
        else {
            continue;
        };
        let t = t.fixed_offset();
        let branch = event.git_branch.filter(|s| !s.trim().is_empty());
        include(days, t, t, cwd.clone(), branch);
    }
}

struct Cached {
    stamp: (SystemTime, u64),
    progress: Progress,
}

#[derive(Default)]
pub struct Cache(HashMap<LogPart, Cached>);

/// Endet das Log an `offset` mit einem Zeilenumbruch? Sonst wurde die Datei
/// ersetzt statt verlängert und muss ganz gelesen werden.
fn line_end_at(file: &mut File, offset: u64) -> io::Result<bool> {
    if offset == 0 {
        return Ok(true);
    }
    let mut last = [0];
    file.seek(SeekFrom::Start(offset - 1))?;
    file.read_exact(&mut last)?;
    Ok(last[0] == b'\n')
}

impl Cache {
    fn read(&mut self, part: &LogPart, provider: Provider) -> io::Result<Cached> {
        let meta = part.path.metadata()?;
        let stamp = (meta.modified()?, meta.len());
        let old = match self.0.remove(part) {
            Some(hit) if hit.stamp == stamp => return Ok(hit),
            Some(hit) if hit.stamp.1 < stamp.1 => Some(hit.progress),
            _ => None,
        };
        let mut file = File::open(&part.path)?;
        let limit = part.end.unwrap_or(u64::MAX);
        // Laufende Sessions hängen nur an. Dann ab der letzten vollständigen
        // Zeile weiterlesen, statt große Logs alle 30 s ganz einzulesen.
        if !is_compressed(&part.path) {
            if let Some(mut progress) =
                old.filter(|p| p.consumed > 0 && p.consumed <= stamp.1.min(limit))
            {
                if line_end_at(&mut file, progress.consumed)? {
                    file.seek(SeekFrom::Start(progress.consumed))?;
                    let rest = limit.saturating_sub(progress.consumed);
                    read_activity(
                        BufReader::new(file.take(rest)),
                        provider,
                        &Local,
                        &mut progress,
                    )?;
                    return Ok(Cached { stamp, progress });
                }
                file.seek(SeekFrom::Start(0))?;
            }
        }
        let reader: Box<dyn Read> = if is_compressed(&part.path) {
            Box::new(zstd::Decoder::new(file)?)
        } else {
            Box::new(file)
        };
        let mut progress = Progress::default();
        read_activity(
            BufReader::new(reader.take(limit)),
            provider,
            &Local,
            &mut progress,
        )?;
        Ok(Cached { stamp, progress })
    }

    /// Teure Dateizugriffe nur beim ersten Aufruf und für geänderte Dateien.
    /// Die Kalendernavigation arbeitet danach nur noch auf dem Tagesindex.
    pub fn build(&mut self, sources: Sources, pattern: &str) -> Journal {
        let regex = ticket_regex(pattern);
        let mut journal = Journal {
            today: Local::now().date_naive(),
            days: BTreeMap::new(),
            unreadable: 0,
            invalid_pattern: regex.is_err(),
        };
        let regex = regex.ok().flatten();
        let mut updated = HashMap::new();
        for source in sources.sessions {
            let mut days = Days::new();
            for part in source.parts {
                let Ok(cached) = self.read(&part, Provider::from_key(&source.id)) else {
                    journal.unreadable += 1;
                    continue;
                };
                for span in cached.progress.days.values() {
                    let branches = if span.branches.is_empty() {
                        part.recorded_branch.as_slice()
                    } else {
                        &span.branches
                    };
                    include(
                        &mut days,
                        span.first,
                        span.last,
                        span.cwd.clone(),
                        branches.iter().cloned(),
                    );
                }
                updated.insert(part, cached);
            }
            let title = source.full_title.as_deref().unwrap_or(&source.title);
            let last_day = days.keys().next_back().copied();
            for (day, span) in days {
                // Der Session-Scan kann nach einem Worktree-Wechsel einen weiteren
                // Branch kennen. Dieser gehört nur zum letzten aktiven Tag.
                let fallback = source
                    .session_branch
                    .as_deref()
                    .filter(|_| Some(day) == last_day);
                let branches = span
                    .branches
                    .iter()
                    .rev()
                    .map(String::as_str)
                    .chain(fallback);
                // Auch für inzwischen entfernte Worktrees den damaligen
                // Pfad zeigen, sofern er im Verlauf vorhanden ist.
                let repo = match span.cwd.as_deref() {
                    Some(dir) => sources.repos.name_for(dir).unwrap_or(dir),
                    None => &source.repo,
                };
                // Bei HEAD steckt das Ticket oft nur im Worktree-Namen.
                // Bei einem vollständigen Pfad keine übergeordneten Ordner durchsuchen.
                let name = repo.rsplit(['/', '\\']).find(|s| !s.is_empty());
                let (ticket, matched) = ticket_and_branch(regex.as_ref(), title, branches, name);
                let branch = matched.or_else(|| span.branches.last().map(String::as_str));
                journal.days.entry(day).or_default().push(Entry {
                    id: source.id.clone(),
                    title: source.title.clone(),
                    repo: repo.to_owned(),
                    branch: branch.map(str::to_owned),
                    ticket: ticket.map(str::to_owned),
                    start: span.first,
                    end: span.last,
                });
            }
        }
        self.0 = updated;
        for entries in journal.days.values_mut() {
            entries.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| a.id.cmp(&b.id)));
        }
        journal
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude_sessions::{scan_sessions, SessionCache};
    use crate::codex_sessions::{merge, CodexCache};
    use crate::config::{default_ticket_regex, AppConfig};
    use crate::git::RepoInfo;
    use chrono::Datelike;
    use serde_json::json;
    use std::fs;

    #[test]
    fn ticket_matches_title_before_branch_and_empty_disables_it() {
        let re = ticket_regex(&default_ticket_regex()).unwrap();
        let branch = Some("fix/API-87-refresh");
        assert_eq!(
            ticket(re.as_ref(), "Fix APP-241 · SSO", branch),
            Some("APP-241")
        );
        assert_eq!(ticket(re.as_ref(), "Refresh", branch), Some("API-87"));
        assert_eq!(ticket(re.as_ref(), "Refresh", None), None);
        assert_eq!(
            ticket(re.as_ref(), "Fix UTF-8 and SHA-256 via GPT-4", branch),
            Some("API-87")
        );
        assert_eq!(
            ticket(re.as_ref(), "ISO-8601 dates for APP-3", branch),
            Some("APP-3")
        );
        assert!(ticket_regex("[").is_err());
        assert!(ticket_regex(" ").unwrap().is_none());
        let mut cfg = serde_json::to_value(AppConfig::default()).unwrap();
        cfg.as_object_mut()
            .unwrap()
            .remove("work_week_ticket_regex");
        let old: AppConfig = serde_json::from_value(cfg.clone()).unwrap();
        assert_eq!(old.work_week_ticket_regex, default_ticket_regex());
        cfg["work_week_ticket_regex"] = json!(r"#\d+");
        let custom: AppConfig = serde_json::from_value(cfg).unwrap();
        let re = ticket_regex(&custom.work_week_ticket_regex).unwrap();
        assert_eq!(ticket(re.as_ref(), "Issue #19", branch), Some("#19"));
    }

    #[test]
    fn local_days_ignore_metadata_and_do_not_fill_inactive_days() {
        let raw = br#"{"type":"user","timestamp":"2026-03-01T22:55:00.500Z","gitBranch":"ABC-1"}
{"type":"assistant","timestamp":"2026-03-01T23:10:00Z","gitBranch":"ABC-2"}
{"type":"user","timestamp":"2026-03-02T00:02:00+01:00"}
{"type":"assistant","timestamp":"2026-03-02T09:00:00Z","isSidechain":true}
{"type":"user","timestamp":"2026-03-02T10:00:00Z","isMeta":true}
{"type":"custom-title","timestamp":"2026-03-03T08:00:00Z"}
{"type":"assistant","timestamp":"2026-03-04T08:00:00Z"}
{"type":"assistant","timestamp":"invalid"}
{"type":"assistant""#;
        let days = activity(
            &raw[..],
            Provider::Claude,
            &FixedOffset::east_opt(3600).unwrap(),
        )
        .unwrap();
        assert_eq!(
            days.keys().map(Datelike::day).collect::<Vec<_>>(),
            [1, 2, 4]
        );
        let span = &days[&NaiveDate::from_ymd_opt(2026, 3, 2).unwrap()];
        assert_eq!(span.first.format("%H:%M").to_string(), "00:02");
        assert_eq!(span.last.format("%H:%M").to_string(), "00:10");
        assert_eq!(span.branches.last().map(String::as_str), Some("ABC-2"));
    }

    #[test]
    fn codex_journal_keeps_recorded_branch_when_worktree_branch_changes() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("sessions");
        let start = home.path().join("main");
        let wt = home.path().join("wt");
        for path in [&dir, &start, &wt] {
            fs::create_dir(path).unwrap();
        }
        let id = "019b1122-aabb-7ccd-8eff-000011112222";
        let meta = json!({"type":"session_meta","payload":{"id":id,"cwd":start,
            "git":{"branch":"feature/ABC-17"}}});
        let prompt = json!({"type":"event_msg","timestamp":"2026-03-02T10:00:00Z",
            "payload":{"type":"user_message","message":"Login"}});
        let turn = json!({"type":"turn_context","payload":{"cwd":wt}});
        fs::write(
            dir.join("rollout.jsonl"),
            format!("{meta}\n{prompt}\n{turn}\n"),
        )
        .unwrap();
        let mut repo = RepoInfo::new(start, "main".into(), false, false);
        let mut cache = Cache::default();
        let mut codex = CodexCache::default();
        for branch in ["feature/ABC-18", "feature/ABC-19"] {
            repo.worktrees = vec![crate::git::WorktreeHead {
                path: wt.clone(),
                branch: Some(branch.into()),
            }];
            let mut scan = SessionScan::default();
            merge(
                home.path(),
                std::slice::from_ref(&repo),
                &mut codex,
                &mut scan,
            );
            assert_eq!(scan.entries[0].session.git_branch.as_deref(), Some(branch));
            let journal = cache.build(sources(&scan), &default_ticket_regex());
            let entry = &journal.days.first_key_value().unwrap().1[0];
            assert_eq!(entry.branch.as_deref(), Some("feature/ABC-17"));
            assert_eq!(entry.ticket.as_deref(), Some("ABC-17"));
        }
    }

    #[test]
    fn both_providers_use_the_worktree_of_each_day_and_match_the_session_branch() {
        let home = tempfile::tempdir().unwrap();
        let projects = home.path().join("projects");
        let sessions = home.path().join("sessions");
        let main = home.path().join("main");
        let wt = home.path().join("review");
        for path in [
            projects.join("a"),
            sessions.clone(),
            main.join("src"),
            wt.clone(),
        ] {
            fs::create_dir_all(path).unwrap();
        }
        let mut repo = RepoInfo::new(main.clone(), "main".into(), false, false);
        let branch = "feature-AB-1239-v2";
        repo.worktrees.push(crate::git::WorktreeHead {
            path: wt.clone(),
            branch: Some(branch.into()),
        });
        let repos = [repo];
        let first = "2026-03-02T10:00:00Z";
        let second = "2026-03-03T10:00:00Z";
        let user = json!({"type":"user","cwd":main.join("src"),"timestamp":first,"message":{"content":"Login"}});
        let review = json!({"type":"assistant","cwd":wt,"timestamp":second});
        let last = json!({"type":"last-prompt","gitBranch":branch,"lastPrompt":"Tests"});
        fs::write(
            projects.join("a/s.jsonl"),
            format!("{user}\n{review}\n{last}\n"),
        )
        .unwrap();
        let id = "019b1122-aabb-7ccd-8eff-000011112222";
        let meta =
            json!({"type":"session_meta","payload":{"id":id,"cwd":main,"git":{"branch":"main"}}});
        let prompt = json!({"type":"event_msg","timestamp":first,"payload":{"type":"user_message","message":"Tests"}});
        let turn = json!({"type":"turn_context","payload":{"cwd":wt}});
        let answer =
            json!({"type":"event_msg","timestamp":second,"payload":{"type":"task_complete"}});
        fs::write(
            sessions.join("rollout.jsonl"),
            format!("{meta}\n{prompt}\n{turn}\n{answer}\n"),
        )
        .unwrap();
        let mut scan = scan_sessions(&projects, &repos, &mut SessionCache::default());
        merge(home.path(), &repos, &mut CodexCache::default(), &mut scan);
        assert_eq!(scan.entries.len(), 2);
        assert!(scan.entries.iter().all(|e| e.repo_name == "review"));
        let mut cache = Cache::default();
        for pattern in [String::new(), default_ticket_regex()] {
            let journal = cache.build(sources(&scan), &pattern);
            let days: Vec<_> = journal
                .days
                .values()
                .map(|rows| rows.iter().map(|e| e.repo.as_str()).collect::<Vec<_>>())
                .collect();
            assert_eq!(days, [["main", "main"], ["review", "review"]]);
            let first = journal.days.first_key_value().unwrap().1;
            assert!(first.iter().all(|row| row.ticket.is_none()));
            for row in journal.days.last_key_value().unwrap().1 {
                if pattern.is_empty() {
                    assert_eq!(row.ticket, None);
                } else {
                    assert_eq!(row.ticket.as_deref(), Some("AB-1239"), "{}", row.id);
                    assert_eq!(row.branch.as_deref(), Some(branch));
                }
            }
        }
    }

    #[test]
    fn codex_ticket_search_uses_full_prompt_and_index_name() {
        let home = tempfile::tempdir().unwrap();
        let sessions = home.path().join("sessions");
        fs::create_dir(&sessions).unwrap();
        let repos = [RepoInfo::new(
            home.path().to_owned(),
            "main".into(),
            false,
            false,
        )];
        let id = "019b1122-aabb-7ccd-8eff-000011112222";
        let meta = json!({"type":"session_meta","payload":{"id":id,"cwd":home.path(),"git":{"branch":"ABC-1"}}});
        let prompt = json!({"type":"event_msg","timestamp":"2026-03-02T10:00:00Z",
            "payload":{"type":"user_message","message":format!("{} ABC-9876", "ü".repeat(400))}});
        fs::write(
            sessions.join("rollout.jsonl"),
            format!("{meta}\n{prompt}\n"),
        )
        .unwrap();
        let mut codex = CodexCache::default();
        let mut cache = Cache::default();
        for (limit, expected) in [(320, "ABC-9876"), (240, "ABC-12345")] {
            if limit == 240 {
                let name = json!({"id":id,"thread_name":format!("{} ABC-12345", "ü".repeat(233))});
                fs::write(home.path().join("session_index.jsonl"), name.to_string()).unwrap();
            }
            let mut scan = SessionScan::default();
            merge(home.path(), &repos, &mut codex, &mut scan);
            let journal = cache.build(sources(&scan), &default_ticket_regex());
            let row = &journal.days.first_key_value().unwrap().1[0];
            assert_eq!(row.title.chars().count(), limit + 1);
            assert_eq!(row.ticket.as_deref(), Some(expected));
        }
    }

    #[test]
    fn duplicate_claude_id_uses_one_consistent_log_and_repo() {
        let home = tempfile::tempdir().unwrap();
        let projects = home.path().join("projects");
        let mut repos = Vec::new();
        for name in ["b", "a"] {
            let repo = home.path().join(name);
            let dir = projects.join(name);
            fs::create_dir(&repo).unwrap();
            fs::create_dir_all(&dir).unwrap();
            let user = json!({"type":"user","cwd":repo,"gitBranch":name,
                "timestamp":"2026-03-02T10:00:00Z","message":{"content":name}});
            let path = dir.join("same.jsonl");
            fs::write(&path, format!("{user}\n")).unwrap();
            File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(SystemTime::UNIX_EPOCH)
                .unwrap();
            repos.push(RepoInfo::new(repo, "main".into(), false, false));
        }
        let mut cache = SessionCache::default();
        let mut check = |expected: &str| {
            let scan = scan_sessions(&projects, &repos, &mut cache);
            assert_eq!(scan.all["same"].title, expected);
            assert_eq!(scan.entries.len(), 1);
            let journal = Cache::default().build(sources(&scan), "");
            let rows = journal.days.first_key_value().unwrap().1;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].repo, expected);
            assert_eq!(rows[0].branch.as_deref(), Some(expected));
        };
        check("a");
        File::options()
            .write(true)
            .open(projects.join("b/same.jsonl"))
            .unwrap()
            .set_modified(SystemTime::now())
            .unwrap();
        check("b");
    }

    #[test]
    fn claude_uses_the_days_worktree_name_when_branch_is_head() {
        let home = tempfile::tempdir().unwrap();
        let projects = home.path().join("projects");
        let main = home.path().join("main");
        let wt = home.path().join("feature-AB-1236-v2");
        for dir in [projects.join("repo"), main.clone(), wt.join("src")] {
            fs::create_dir_all(dir).unwrap();
        }
        let mut repo = RepoInfo::new(main.clone(), "main".into(), false, false);
        repo.worktrees.push(crate::git::WorktreeHead {
            path: wt.clone(),
            branch: None,
        });
        let user = json!({"type":"user","cwd":wt.join("src"),"gitBranch":"HEAD",
            "timestamp":"2026-03-21T10:00:00Z","message":{"content":"Unblock tasks"}});
        let next = json!({"type":"assistant","cwd":wt,"gitBranch":"feature/AB-1234",
            "timestamp":"2026-03-22T10:00:00Z"});
        let last = json!({"type":"assistant","cwd":main,"gitBranch":"main",
            "timestamp":"2026-03-23T10:00:00Z"});
        fs::write(
            projects.join("repo/s.jsonl"),
            format!("{user}\n{next}\n{last}\n"),
        )
        .unwrap();
        let scan = scan_sessions(&projects, &[repo], &mut SessionCache::default());
        let mut cache = Cache::default();
        let journal = cache.build(sources(&scan), &default_ticket_regex());
        let rows: Vec<_> = journal.days.values().map(|day| &day[0]).collect();
        assert_eq!(rows[0].repo, "feature-AB-1236-v2");
        assert_eq!(rows[0].branch.as_deref(), Some("HEAD"));
        assert_eq!(rows[0].ticket.as_deref(), Some("AB-1236"));
        assert_eq!(rows[1].ticket.as_deref(), Some("AB-1234"));
        assert_eq!(rows[2].ticket, None);
        let disabled = cache.build(sources(&scan), "");
        assert!(disabled
            .days
            .values()
            .flatten()
            .all(|row| row.ticket.is_none()));
    }

    #[test]
    fn returning_to_main_keeps_the_last_ticket_branch_of_that_day() {
        let dir = tempfile::tempdir().unwrap();
        let projects = dir.path().join("projects");
        fs::create_dir_all(projects.join("repo")).unwrap();
        let mut log = String::new();
        for (hour, branch) in [
            (10, "fix/AB-5000"),
            (11, "feature-AB-1239-v2"),
            (12, "main"),
        ] {
            let event = json!({"type":"user","cwd":dir.path(),"gitBranch":branch,
                "timestamp":format!("2026-03-02T{hour}:00:00Z"),"message":{"content":"Login"}});
            log.push_str(&format!("{event}\n"));
        }
        fs::write(projects.join("repo/s.jsonl"), log).unwrap();
        let repo = RepoInfo::new(dir.path().into(), "main".into(), false, false);
        let scan = scan_sessions(&projects, &[repo], &mut SessionCache::default());
        let mut cache = Cache::default();
        let journal = cache.build(sources(&scan), &default_ticket_regex());
        let row = &journal.days.first_key_value().unwrap().1[0];
        assert_eq!(row.ticket.as_deref(), Some("AB-1239"));
        assert_eq!(row.branch.as_deref(), Some("feature-AB-1239-v2"));
        let custom = cache.build(sources(&scan), "AB-5[0-9]+");
        assert_eq!(
            custom.days.first_key_value().unwrap().1[0]
                .ticket
                .as_deref(),
            Some("AB-5000")
        );
    }

    #[test]
    fn same_session_links_days_in_both_directions_across_ticket_changes() {
        use std::io::Write;
        let mut file = tempfile::NamedTempFile::new().unwrap();
        for (day, branch) in [(2, "main"), (3, "feature/ABC-17"), (4, "feature/ABC-18")] {
            let event = json!({"type":"user","timestamp":format!("2026-03-0{day}T10:00:00Z"),
                "gitBranch":branch});
            writeln!(file, "{event}").unwrap();
        }
        let source = Source {
            full_title: None,
            id: "same".into(),
            title: "Login".into(),
            repo: "repo".into(),
            session_branch: Some("feature/ABC-18".into()),
            parts: vec![LogPart::whole(file.path().to_owned(), None)],
        };
        let journal = Cache::default().build(
            Sources {
                repos: RepoMatcher::default(),
                sessions: vec![source],
            },
            &default_ticket_regex(),
        );
        let days: Vec<_> = journal.days.values().map(|rows| &rows[0]).collect();
        assert_eq!(days[0].ticket, None);
        assert_eq!(days[1].ticket.as_deref(), Some("ABC-17"));
        assert!(days[0].same_topic(days[1]));
        assert!(days[1].same_topic(days[0]));
        assert!(days[1].same_topic(days[2]));
    }

    #[test]
    fn rewritten_log_of_same_size_replaces_cached_activity() {
        let dir = tempfile::tempdir().unwrap();
        let part = LogPart::whole(dir.path().join("s.jsonl"), None);
        let event = json!({"type":"user","timestamp":"2026-03-02T10:00:00Z","gitBranch":"APP-1"});
        fs::write(&part.path, format!("{event}\n")).unwrap();
        File::options()
            .write(true)
            .open(&part.path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH)
            .unwrap();
        let mut cache = Cache::default();
        let old = cache.read(&part, Provider::Claude).unwrap();
        cache.0.insert(part.clone(), old);

        fs::write(&part.path, format!("{event}\n").replace("APP-1", "APP-2")).unwrap();
        let updated = cache.read(&part, Provider::Claude).unwrap();
        let span = updated.progress.days.first_key_value().unwrap().1;
        assert_eq!(span.branches.last().map(String::as_str), Some("APP-2"));
    }

    #[test]
    fn growing_log_is_continued_and_matches_a_full_read() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        let part = LogPart::whole(path.clone(), Some("main".into()));
        let first = concat!(
            r#"{"type":"user","timestamp":"2026-03-02T08:00:00Z","cwd":"/a"}"#,
            "\n",
            r#"{"type":"assistant","timestamp":"2026-03-02T09:00:00Z","gitBranch":"APP-1"}"#,
            "\n",
            r#"{"type":"assistant","timestamp":"2026-03-02T09:30:00Z""#,
        );
        fs::write(&path, first).unwrap();
        let mut cache = Cache::default();
        let read = |cache: &mut Cache| {
            let cached = cache.read(&part, Provider::Claude).unwrap();
            let progress = &cached.progress;
            let days: Vec<_> = progress
                .days
                .values()
                .map(|s| (s.first, s.last, s.cwd.clone(), s.branches.clone()))
                .collect();
            let consumed = progress.consumed;
            cache.0.insert(part.clone(), cached);
            (days, consumed)
        };
        let (_, consumed) = read(&mut cache);
        let complete = first.rfind('\n').unwrap() as u64 + 1;
        assert_eq!(consumed, complete, "angeschnittene Zeile nicht zählen");

        let more = concat!(
            "}\n",
            r#"{"type":"user","timestamp":"2026-03-03T10:00:00Z"}"#,
            "\n",
        );
        fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(more.as_bytes())
            .unwrap();
        let continued = read(&mut cache);
        let full = read(&mut Cache::default());
        assert_eq!(continued, full);
        assert_eq!(continued.0.len(), 2);
        assert_eq!(
            continued.0[1].2.as_deref(),
            Some("/a"),
            "Ordner bleibt gültig"
        );

        // Ersetzt statt verlängert: ganz neu lesen
        fs::write(&path, format!("{}\n", "x".repeat(200))).unwrap();
        assert!(read(&mut cache).0.is_empty());
    }

    #[test]
    fn scan_merges_both_providers_and_only_retained_codex_activity() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let projects = home.join("projects");
        let sessions = home.join("sessions");
        fs::create_dir_all(projects.join("repo")).unwrap();
        fs::create_dir(&sessions).unwrap();
        let repo = RepoInfo::new(home.into(), "main".into(), false, false);
        let repos = [repo];
        let time = |hour| {
            Local
                .with_ymd_and_hms(2026, 12, 9, hour, 0, 0)
                .unwrap()
                .to_rfc3339()
        };
        let claude = projects.join("repo/claude-id.jsonl");
        let user = json!({"type":"user","cwd":home,"gitBranch":"feature/ABC-17",
            "timestamp":time(9),"message":{"content":"Login"}});
        let answer = json!({"type":"assistant","timestamp":time(10)});
        fs::write(&claude, format!("{user}\n{answer}\n")).unwrap();
        let id = "019b1122-aabb-7ccd-8eff-000011112222";
        let name = format!("rollout-2026-12-09T08-00-00-{id}");
        let meta =
            json!({"type":"session_meta","timestamp":time(6),"payload":{"cwd":home,"id":id}});
        let prompt = json!({"type":"event_msg","timestamp":time(8),
            "payload":{"type":"user_message","message":"ABC-17 Tests"}});
        let prefix = format!("{meta}\n{prompt}\n");
        let done = |hour| json!({"type":"event_msg","timestamp":time(hour),"payload":{"type":"task_complete"}});
        let original = format!("{prefix}{}\n", done(20));
        fs::write(
            sessions.join(format!("{name}.jsonl.zst")),
            zstd::encode_all(original.as_bytes(), 1).unwrap(),
        )
        .unwrap();
        let reverted = json!({"type":"session_meta","payload":{"cwd":home,"id":id,
            "history_base":{"thread_id":id,"end_byte_offset":prefix.len()}}});
        fs::write(
            sessions.join(format!("{name}_019b1122-aabb-7ccd-8eff-000011112223.jsonl")),
            format!("{reverted}\n{}\n", done(11)),
        )
        .unwrap();
        let mut scan = scan_sessions(&projects, &repos, &mut SessionCache::default());
        merge(home, &repos, &mut CodexCache::default(), &mut scan);
        let mut cache = Cache::default();
        let journal = cache.build(sources(&scan), &default_ticket_regex());
        assert_eq!(journal.days.len(), 1);
        let (day, rows) = journal.days.first_key_value().unwrap();
        assert_eq!(day.day(), 9);
        assert_eq!(rows.len(), 2);
        assert!(rows[0].same_topic(&rows[1]));
        assert_eq!(rows[0].times(), "08:00–11:00");
        assert_eq!(rows[1].times(), "09:00–10:00");
        assert_eq!(rows[1].ticket.as_deref(), Some("ABC-17"));
        let later = json!({"type":"assistant","timestamp":time(13)});
        fs::write(&claude, format!("{user}\n{answer}\n{later}\n")).unwrap();
        let journal = cache.build(sources(&scan), "");
        assert_eq!(journal.days[day][1].times(), "09:00–13:00");
        assert!(!journal.days[day][0].same_topic(&journal.days[day][1]));
        fs::remove_file(claude).unwrap();
        let journal = cache.build(sources(&scan), "[");
        assert!(journal.invalid_pattern);
        assert_eq!(journal.unreadable, 1);
        assert_eq!(journal.days[day].len(), 1);
    }
}
