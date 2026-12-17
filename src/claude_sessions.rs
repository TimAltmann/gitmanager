//! Claude-Code-Sessions finden, einlesen und Repos zuordnen.
//!
//! Claude Code legt jede Session als JSONL-Datei unter
//! `<config>/projects/<kodierter-pfad>/<session-id>.jsonl` ab. Der
//! Ordnername ist verlustbehaftet kodiert, maßgeblich ist das Feld `cwd`
//! in den Zeilen.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::config::{AgentLaunchMode, AgentProfile, AppConfig};
use crate::git::RepoInfo;

/// Bytes vom Dateianfang (bis zum ersten `cwd` und zur ersten Frage)
pub(crate) const HEAD_BYTES: u64 = 256 * 1024;
/// Bytes vom Dateiende (neuester Titel und letzter Prompt)
pub(crate) const TAIL_BYTES: u64 = 64 * 1024;

/// Claude behält die bisherigen IDs für Favoriten und Live-Zuordnung.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Claude,
    Codex,
}

impl Provider {
    pub fn from_key(key: &str) -> Self {
        if key.starts_with("codex:") {
            Self::Codex
        } else {
            Self::Claude
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
        }
    }
    pub fn agent_id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    /// In der globalen Agentenauswahl aktiviert und noch konfiguriert.
    pub fn active_profile(self, config: &AppConfig) -> Option<&AgentProfile> {
        let id = self.agent_id();
        if !config.is_agent_active(id) {
            return None;
        }
        config.agents.iter().find(|agent| agent.id == id)
    }
}

/// Eine Session im gemeinsamen Verlauf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiSession {
    /// Pfad zur Codex-Datei, deren Name zusätzlich einen Zeitstempel enthält.
    pub rollout: Option<PathBuf>,
    /// Claude-ID oder codex:<UUID>.
    pub id: String,
    /// Startordner (erstes `cwd`) zum Fortsetzen. Fehlt er bei Codex,
    /// wird der aktuelle Arbeitsordner verwendet.
    pub cwd: String,
    /// Alle Arbeitsordner der Session, zuletzt benutzter zuerst (ohne
    /// Doppelte). Claude kann die Session in einem Ordner starten und dann in
    /// einen Worktree wechseln: zugeordnet wird nach diesen Ordnern, leer =
    /// nur `cwd`.
    pub work_dirs: Vec<String>,
    /// `custom-title` > `ai-title` > erste Frage > letzter Prompt
    pub title: String,
    pub last_prompt: Option<String>,
    /// Letzter nicht-leerer `gitBranch`
    pub git_branch: Option<String>,
    /// Änderungszeit der Datei (Unix-Sekunden)
    pub last_activity: i64,
}

/// Git-Bash-Laufwerkspfade (`/c/...`) gibt es nur unter Windows; unter
/// Linux ist `/d/projects` ein ganz normaler Pfad.
const GITBASH_PATHS: bool = cfg!(windows);

/// Laufwerksbuchstabe eines Git-Bash-Pfads (`/c` oder `/c/...`).
fn gitbash_drive(p: &str, gitbash: bool) -> Option<char> {
    let b = p.as_bytes();
    (gitbash
        && b.len() >= 2
        && b[0] == b'/'
        && b[1].is_ascii_alphabetic()
        && (b.len() == 2 || b[2] == b'/'))
        .then(|| b[1] as char)
}

/// Vergleichsschlüssel für Pfade: `C:\Code\X\`, `/c/Code/x` und
/// `c:/code/x` → `c:/code/x`. Klein geschrieben und mit Git-Bash-Pfaden nur
/// unter Windows; unter Linux unterscheiden sich `/a/App` und `/a/app`.
pub fn path_key(p: &str) -> String {
    path_key_with(p, GITBASH_PATHS)
}

fn path_key_with(p: &str, windows: bool) -> String {
    let mut s = if p.starts_with(r"\\?\") {
        crate::git::strip_verbatim(Path::new(p))
            .to_string_lossy()
            .replace('\\', "/")
    } else {
        p.replace('\\', "/")
    };
    // Wie `AppConfig::repo_state_key`: nur Windows ist case-insensitiv
    if windows {
        s = s.to_lowercase();
    }
    if let Some(drive) = gitbash_drive(&s, windows) {
        s = format!("{drive}:{}", &s[2..]);
    }
    while s.len() > 1 && s.ends_with('/') && !s.ends_with(":/") {
        s.pop();
    }
    s
}

/// Git-Bash-Pfad (`/c/Code/x`) unter Windows als Windows-Pfad
/// (`C:\Code\x`), sonst unverändert.
pub fn display_cwd(raw: &str) -> String {
    display_cwd_with(raw, GITBASH_PATHS)
}

fn display_cwd_with(raw: &str, gitbash: bool) -> String {
    if raw.starts_with(r"\\?\") {
        return crate::git::strip_verbatim(Path::new(raw))
            .to_string_lossy()
            .into_owned();
    }
    match gitbash_drive(raw, gitbash) {
        Some(drive) if raw.len() > 2 => {
            format!(
                "{}:{}",
                drive.to_ascii_uppercase(),
                raw[2..].replace('/', "\\")
            )
        }
        _ => raw.to_string(),
    }
}

/// Pfad mit den Trennern des Systems: libgit2 liefert Worktree-Pfade unter
/// Windows mit `/` (`C:/Code/wt`), Explorer und IDEs brauchen `\`.
pub fn native_path(raw: &str) -> String {
    let raw = display_cwd(raw);
    if cfg!(windows) {
        raw.replace('/', "\\")
    } else {
        raw
    }
}

/// Liest Kopf und Ende einer Session-Datei. `None` ohne `cwd`, ohne
/// Unterhaltung (kein Titel, keine Frage, kein Prompt) oder bei Lesefehlern.
pub fn parse_session(path: &Path) -> Option<AiSession> {
    let id = path.file_stem()?.to_string_lossy().into_owned();
    let file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64);

    let (head, tail) = read_session_parts(file, meta.len())?;
    parse_session_bytes(&id, &head, &tail, mtime)
}

/// Ab der aktuellen Position noch `len` Bytes.
pub(crate) fn read_session_parts(
    mut file: impl Read + Seek,
    len: u64,
) -> Option<(Vec<u8>, Vec<u8>)> {
    // Passt die Datei in Kopf + Ende, ganz lesen: sonst ginge die Zeile an
    // der Grenze verloren (im Kopf angeschnitten, im Ende verworfen)
    let head_bytes = if len <= HEAD_BYTES + TAIL_BYTES {
        len
    } else {
        HEAD_BYTES
    };
    let mut head = Vec::new();
    (&mut file).take(head_bytes).read_to_end(&mut head).ok()?;
    let mut tail = Vec::new();
    if len > head_bytes {
        let n = TAIL_BYTES.min(len - head_bytes);
        file.seek(SeekFrom::Current((len - head_bytes - n) as i64))
            .ok()?;
        file.take(n).read_to_end(&mut tail).ok()?;
    }
    Some((head, tail))
}

/// Text einer Nutzer-Nachricht (String oder Liste von Text-Blöcken).
pub(crate) fn message_text(v: &Value) -> Option<String> {
    match v.pointer("/message/content")? {
        Value::String(s) => Some(s.clone()),
        Value::Array(parts) => {
            let text: Vec<&str> = parts
                .iter()
                .filter(|p| p.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .collect();
            (!text.is_empty()).then(|| text.join(" "))
        }
        _ => None,
    }
}

/// Eine Zeile: Zeilenumbrüche zu Leerzeichen, außen getrimmt.
fn one_line(s: &str) -> String {
    s.replace(['\r', '\n'], " ").trim().to_string()
}

fn non_empty(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(one_line)
        .filter(|s| !s.is_empty())
}

/// Wertet Kopf und Ende aus. `tail` ist leer, wenn der Kopf die ganze
/// Datei enthält; sonst wird seine erste (angeschnittene) Zeile verworfen.
pub(crate) fn parse_session_bytes(
    id: &str,
    head: &[u8],
    tail: &[u8],
    mtime: i64,
) -> Option<AiSession> {
    let head = String::from_utf8_lossy(head);
    let tail = String::from_utf8_lossy(tail);
    let tail_lines = tail.split('\n').skip(1);

    let mut cwd: Option<String> = None;
    // Älteste zuerst, am Ende umgedreht
    let mut work_dirs: Vec<String> = Vec::new();
    let mut branch = None;
    let mut custom_title = None;
    let mut ai_title = None;
    let mut last_prompt = None;
    let mut first_question = None;

    for raw in head.split('\n').chain(tail_lines) {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(raw) else {
            continue;
        };
        if let Some(dir) = non_empty(&v, "cwd") {
            let dir = display_cwd(&dir);
            if cwd.is_none() {
                cwd = Some(dir.clone());
            }
            let key = path_key(&dir);
            work_dirs.retain(|d: &String| path_key(d) != key);
            work_dirs.push(dir);
        }
        if let Some(b) = non_empty(&v, "gitBranch") {
            branch = Some(b);
        }
        match v.get("type").and_then(Value::as_str) {
            Some("custom-title") => custom_title = non_empty(&v, "customTitle").or(custom_title),
            Some("ai-title") => ai_title = non_empty(&v, "aiTitle").or(ai_title),
            Some("last-prompt") => last_prompt = non_empty(&v, "lastPrompt").or(last_prompt),
            Some("user") if first_question.is_none() => {
                let is_meta = v.get("isMeta").and_then(Value::as_bool) == Some(true);
                if !is_meta {
                    first_question = message_text(&v)
                        .map(|t| one_line(&t))
                        .filter(|t| !t.is_empty() && !t.starts_with('<'));
                }
            }
            _ => {}
        }
    }

    // Ohne Titel, Frage und Prompt (nur Befehle wie `/effort`) gibt es
    // nichts fortzusetzen
    let title = custom_title
        .or(ai_title)
        .or(first_question)
        .or_else(|| last_prompt.clone())?;
    work_dirs.reverse();
    Some(AiSession {
        rollout: None,
        id: id.to_string(),
        cwd: cwd?,
        work_dirs,
        title,
        last_prompt,
        git_branch: branch,
        last_activity: mtime,
    })
}

/// Eine Session mit dem Repo/Worktree, in dem sie liegt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionEntry {
    pub session: AiSession,
    pub repo_path: PathBuf,
    pub repo_name: String,
    /// Verknüpfter Worktree (`RepoInfo::is_linked_worktree`)
    pub is_worktree: bool,
}

/// Ergebnis eines Scans.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionScan {
    /// Sessions in Repos/Worktrees, neueste zuerst
    pub entries: Vec<SessionEntry>,
    /// Alle eingelesenen Sessions nach ID (auch außerhalb der Repos), für
    /// Titel offener Sessions
    pub all: HashMap<String, AiSession>,
    /// Unveränderlicher Teil der Vorschau vor dem aktuellen Codex-Rollout.
    pub codex_history: HashMap<String, Vec<crate::claude_preview::PreviewItem>>,
    /// Beim Scan bekannte Repos und Worktrees für historische Arbeitsordner.
    pub(crate) matcher: RepoMatcher,
    /// Ungekürzte Codex-Titel für die konfigurierbare Ticketsuche.
    pub(crate) full_titles: HashMap<String, std::sync::Arc<str>>,
    /// Quelldateien für Vorschau und den erst bei Bedarf gestarteten Tagesindex.
    pub logs: HashMap<String, Vec<crate::work_week::LogPart>>,
}

impl SessionScan {
    pub fn preview_path(&self, id: &str) -> Option<&Path> {
        Some(self.logs.get(id)?.last()?.path.as_path())
    }
}

/// Ergebnis je Datei, gültig solange Änderungszeit und Größe gleich sind.
#[derive(Debug)]
struct CachedFile {
    mtime: Option<std::time::SystemTime>,
    len: u64,
    session: Option<AiSession>,
    /// Arbeitsordner aus der ganzen Datei (erst gelesen, wenn Kopf und
    /// Ende keinen Repo-Ordner enthalten)
    full_work_dirs: Option<Vec<String>>,
}

/// Ergebnisse je Datei.
#[derive(Debug, Default)]
pub struct SessionCache {
    entries: HashMap<PathBuf, CachedFile>,
}

impl SessionCache {
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

/// `CLAUDE_CONFIG_DIR` oder `~/.claude`.
pub fn claude_config_dir() -> Option<PathBuf> {
    match std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        Some(dir) => Some(PathBuf::from(dir)),
        None => Some(directories::BaseDirs::new()?.home_dir().join(".claude")),
    }
}

/// `<Claude-Ordner>/projects`, falls vorhanden.
pub fn claude_projects_dir() -> Option<PathBuf> {
    let projects = claude_config_dir()?.join("projects");
    projects.is_dir().then_some(projects)
}

impl AiSession {
    /// Ordner zum Fortsetzen. Claude braucht den Startordner, weil die
    /// Session dort abgelegt ist. Codex setzt im zuletzt benutzten
    /// Arbeitsordner fort, demselben, dem die Karte zugeordnet ist.
    pub fn resume_dir(&self) -> &str {
        match Provider::from_key(&self.id) {
            Provider::Codex => self.work_dirs.first().unwrap_or(&self.cwd),
            Provider::Claude => &self.cwd,
        }
    }

    /// Arbeitsordner für die Zuordnung (`work_dirs`, sonst der Startordner).
    fn dirs(&self) -> &[String] {
        if self.work_dirs.is_empty() {
            std::slice::from_ref(&self.cwd)
        } else {
            &self.work_dirs
        }
    }
}

/// Findet zu einem Ordner das Repo mit dem längsten passenden Pfad (ganze
/// Pfadkomponenten).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RepoMatcher {
    keys: Vec<(String, String)>,
}

impl RepoMatcher {
    pub(crate) fn new(repos: &[RepoInfo]) -> Self {
        Self {
            keys: repos
                .iter()
                .map(|r| (path_key(&r.path.to_string_lossy()), r.name.clone()))
                .collect(),
        }
    }

    pub(crate) fn name_for(&self, dir: &str) -> Option<&str> {
        self.repo_for(dir).map(|i| self.keys[i].1.as_str())
    }

    /// Index in `repos`
    fn repo_for(&self, dir: &str) -> Option<usize> {
        let key = path_key(dir);
        self.keys
            .iter()
            .enumerate()
            .filter(|(_, (k, _))| {
                key == *k
                    || key
                        .strip_prefix(k)
                        .is_some_and(|rest| rest.starts_with('/'))
            })
            .max_by_key(|(_, (k, _))| k.len())
            .map(|(i, _)| i)
    }
}

/// Alle `cwd`-Werte der ganzen Datei, zuletzt benutzter zuerst, ohne
/// Doppelte. Sucht nur nach `"cwd":"` statt jede Zeile zu parsen.
fn read_work_dirs(path: &Path) -> Option<Vec<String>> {
    let bytes = std::fs::read(path).ok()?;
    Some(work_dirs_in(&bytes))
}

pub(crate) fn work_dirs_in(bytes: &[u8]) -> Vec<String> {
    const NEEDLE: &[u8] = b"\"cwd\":";
    let mut dirs: Vec<String> = Vec::new();
    let mut pos = 0;
    while let Some(off) = bytes[pos..].windows(NEEDLE.len()).position(|w| w == NEEDLE) {
        let start = pos + off + NEEDLE.len();
        pos = start;
        let value = serde_json::Deserializer::from_slice(&bytes[start..])
            .into_iter::<String>()
            .next()
            .and_then(Result::ok);
        let Some(dir) = value.map(|v| one_line(&v)).filter(|v| !v.is_empty()) else {
            continue;
        };
        let dir = display_cwd(&dir);
        let key = path_key(&dir);
        dirs.retain(|d| path_key(d) != key);
        dirs.push(dir);
    }
    dirs.reverse();
    dirs
}

/// Ordnet jede Session dem Repo/Worktree zu: der zuletzt benutzte
/// Arbeitsordner (`work_dirs`), der in einem Repo liegt und noch existiert;
/// je Ordner gewinnt der längste passende Repo-Pfad (ganze
/// Pfadkomponenten). Nur Claude braucht zum Fortsetzen zwingend den
/// ursprünglichen Startordner. Neueste zuerst.
pub fn assign_to_repos(
    sessions: Vec<AiSession>,
    repos: &[RepoInfo],
    exists: impl Fn(&str) -> bool,
) -> Vec<SessionEntry> {
    let matcher = RepoMatcher::new(repos);
    let mut entries: Vec<_> = sessions
        .into_iter()
        .filter_map(|s| assign_session(s, repos, &matcher, &exists))
        .collect();
    entries.sort_by_key(|e| std::cmp::Reverse(e.session.last_activity));
    entries
}

fn assign_session(
    mut session: AiSession,
    repos: &[RepoInfo],
    matcher: &RepoMatcher,
    exists: impl Fn(&str) -> bool,
) -> Option<SessionEntry> {
    let codex = Provider::from_key(&session.id) == Provider::Codex;
    let best = session
        .dirs()
        .iter()
        .find_map(|d| matcher.repo_for(d).filter(|_| exists(d)).map(|i| (i, d)));
    let (i, dir) = if let Some(found) = best {
        found
    } else if codex && !session.work_dirs.is_empty() {
        // Nur bei einem gelöschten Worktree auf den Startordner
        // zurückfallen. Ein vorhandenes fremdes Repo bleibt außen vor.
        let i = matcher.repo_for(&session.cwd)?;
        if exists(&session.work_dirs[0]) || !exists(&session.cwd) {
            return None;
        }
        session.work_dirs.clear();
        (i, &session.cwd)
    } else {
        return None;
    };
    let repo = &repos[i];
    // Codex protokolliert den Branch nur für den Startordner.
    let moved = codex && dir != &session.cwd && matcher.repo_for(&session.cwd) != Some(i);
    if dir != &session.cwd && !exists(&session.cwd) {
        if !codex {
            return None;
        }
        session.cwd = dir.clone();
    }
    if moved {
        session.git_branch = (!repo.branch.is_empty()).then(|| repo.branch.clone());
    }
    Some(SessionEntry {
        session,
        repo_path: repo.path.clone(),
        repo_name: repo.name.clone(),
        is_worktree: repo.is_linked_worktree,
    })
}

/// Zuordnungsziele: die gescannten Repos plus ihre Worktrees, die nicht
/// selbst in der Liste stehen (z. B. unter einem Worktree-Ordner außerhalb
/// der Suchpfade). Solche Worktrees bekommen ihren Ordnernamen als Namen;
/// verknüpft ist ein Worktree, dessen `.git` eine Datei ist.
pub fn session_targets(repos: &[RepoInfo]) -> Vec<RepoInfo> {
    session_targets_with(repos, |p| p.join(".git").is_file())
}

fn session_targets_with(repos: &[RepoInfo], is_linked: impl Fn(&Path) -> bool) -> Vec<RepoInfo> {
    let mut seen: HashSet<String> = repos
        .iter()
        .map(|r| path_key(&r.path.to_string_lossy()))
        .collect();
    let mut out = repos.to_vec();
    for repo in repos {
        for wt in &repo.worktrees {
            if !seen.insert(path_key(&wt.path.to_string_lossy())) {
                continue;
            }
            let path: PathBuf = native_path(&wt.path.to_string_lossy()).into();
            let branch = wt.branch.clone().unwrap_or_default();
            let mut info = RepoInfo::new(path, branch, false, wt.branch.is_none());
            info.is_linked_worktree = is_linked(&info.path);
            info.common_dir = repo.common_dir.clone();
            out.push(info);
        }
    }
    out
}

/// Liest alle `projects/*/*.jsonl` (Unterordner der Projektordner werden
/// ignoriert) und ordnet sie `repos` und deren Worktrees zu.
pub fn scan_sessions(
    projects_dir: &Path,
    repos: &[RepoInfo],
    cache: &mut SessionCache,
) -> SessionScan {
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    let targets = session_targets(repos);
    let matcher = RepoMatcher::new(&targets);
    let project_dirs = std::fs::read_dir(projects_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()));
    for project in project_dirs {
        let files = std::fs::read_dir(project.path())
            .into_iter()
            .flatten()
            .flatten();
        for file in files {
            let path = file.path();
            if path.extension().is_none_or(|e| e != "jsonl") {
                continue;
            }
            let Ok(meta) = file.metadata() else { continue };
            if !meta.is_file() {
                continue;
            }
            let mtime = meta.modified().ok();
            let len = meta.len();
            let fresh = cache
                .entries
                .get(&path)
                .is_some_and(|c| c.mtime == mtime && c.len == len);
            if !fresh {
                let file = CachedFile {
                    mtime,
                    len,
                    session: parse_session(&path),
                    full_work_dirs: None,
                };
                cache.entries.insert(path.clone(), file);
            }
            let Some(cached) = cache.entries.get_mut(&path) else {
                continue;
            };
            seen.insert(path.clone());
            let Some(mut session) = cached.session.clone() else {
                continue;
            };
            // Kopf und Ende liegen außerhalb aller Repos (z. B. gestartet in
            // `C:\Code\worktrees`, gearbeitet im Worktree): die ganze Datei
            // nach Arbeitsordnern durchsuchen
            if !session.dirs().iter().any(|d| matcher.repo_for(d).is_some()) {
                let full = cached
                    .full_work_dirs
                    .get_or_insert_with(|| read_work_dirs(&path).unwrap_or_default());
                if !full.is_empty() {
                    session.work_dirs = full.clone();
                }
            }
            candidates.push((session, mtime, path));
        }
    }
    cache.entries.retain(|p, _| seen.contains(p));
    // Kopierte Projektverläufe können dieselbe ID enthalten. Für Karte,
    // Live-Titel und Journal dieselbe neueste Datei wählen, bei Gleichstand
    // entscheidet der Pfad unabhängig von der Verzeichnisreihenfolge.
    candidates.sort_unstable_by(|(a, ta, pa), (b, tb, pb)| {
        a.id.cmp(&b.id)
            .then_with(|| tb.cmp(ta))
            .then_with(|| pa.cmp(pb))
    });
    let mut entries = Vec::new();
    let mut all = HashMap::new();
    let mut logs = HashMap::new();
    for copies in candidates.chunk_by(|a, b| a.0.id == b.0.id) {
        // Für offene Sessions ohne Repo bleibt die neueste Kopie verfügbar.
        let mut selected = &copies[0];
        for candidate in copies {
            if let Some(entry) = assign_session(candidate.0.clone(), &targets, &matcher, |p| {
                Path::new(p).is_dir()
            }) {
                selected = candidate;
                entries.push(entry);
                break;
            }
        }
        let (session, _, path) = selected;
        logs.insert(
            session.id.clone(),
            vec![crate::work_week::LogPart::whole(path.clone(), None)],
        );
        all.insert(session.id.clone(), session.clone());
    }
    entries.sort_by_key(|e| std::cmp::Reverse(e.session.last_activity));
    SessionScan {
        entries,
        all,
        matcher,
        logs,
        ..Default::default()
    }
}

/// Alle Wörter von `query` kommen (ohne Groß-/Kleinschreibung) in einem der
/// Felder vor; leere Suche passt immer.
pub fn matches_words(fields: &[&str], query: &str) -> bool {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return true;
    }
    let haystack = fields.join("\n").to_lowercase();
    words.iter().all(|w| haystack.contains(w.as_str()))
}

/// Suche über Titel, letzten Prompt, Repo-Name, Repo-Pfad und Branch.
pub fn session_matches_search(entry: &SessionEntry, query: &str) -> bool {
    let s = &entry.session;
    let path = entry.repo_path.to_string_lossy();
    matches_words(
        &[
            Provider::from_key(&s.id).label(),
            &s.title,
            s.last_prompt.as_deref().unwrap_or(""),
            &entry.repo_name,
            &path,
            s.git_branch.as_deref().unwrap_or(""),
        ],
        query,
    )
}

/// Roh-ID ohne Anbieterpräfix an das passende Terminal-Profil übergeben.
pub fn resume_profile(profile: Option<&AgentProfile>, key: &str) -> AgentProfile {
    let provider = Provider::from_key(key);
    let mut p = new_session_profile(profile, provider);
    let (verb, id) = match key.strip_prefix("codex:") {
        Some(id) => ("resume", id),
        None => ("--resume", key),
    };
    match &mut p.command {
        Some(cmd) if p.args.is_empty() => cmd.push_str(&format!(" {verb} {id}")),
        _ => p.args.extend([verb.to_string(), id.to_string()]),
    }
    p
}

pub fn new_session_profile(profile: Option<&AgentProfile>, provider: Provider) -> AgentProfile {
    let mut p = profile.cloned().unwrap_or_else(|| AgentProfile {
        id: provider.agent_id().to_string(),
        display_name: match provider {
            Provider::Claude => "Claude Code",
            Provider::Codex => "Codex (OpenAI)",
        }
        .into(),
        program: provider.agent_id().to_string(),
        args: Vec::new(),
        command: None,
        launch_mode: AgentLaunchMode::Terminal,
        terminal_override: None,
        icon: None,
    });
    p.launch_mode = AgentLaunchMode::Terminal;
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn line(v: serde_json::Value) -> String {
        format!("{v}\n")
    }

    fn user(cwd: &str, text: &str) -> String {
        line(json!({"type":"user","cwd":cwd,"message":{"role":"user","content":text}}))
    }

    fn parse(text: &str) -> Option<AiSession> {
        parse_session_bytes("abc", text.as_bytes(), b"", 100)
    }

    #[test]
    fn path_key_normalizes_windows_and_gitbash() {
        assert_eq!(path_key_with("C:\\Code\\Repo1\\", true), "c:/code/repo1");
        assert_eq!(path_key_with("/c/Code/repo1", true), "c:/code/repo1");
        assert_eq!(path_key_with("c:/code/REPO1", true), "c:/code/repo1");
        assert_eq!(path_key_with("/d/projects/app", false), "/d/projects/app");
        // Linux: Groß-/Kleinschreibung bleibt, `/a/App` ≠ `/a/app`
        assert_eq!(path_key_with("/code/App/", false), "/code/App");
        assert_ne!(
            path_key_with("/code/App", false),
            path_key_with("/code/app", false)
        );
    }

    #[test]
    fn verbatim_paths_match_drive_and_unc_targets() {
        for (raw, normal) in [
            (r"\\?\C:\Dev\App", r"C:\Dev\App"),
            (r"\\?\UNC\srv\share\App", r"\\srv\share\App"),
            (r"\\?\Volume{1}\App", r"\\?\Volume{1}\App"),
        ] {
            assert_eq!(native_path(raw), normal);
            assert_eq!(path_key_with(raw, true), path_key_with(normal, true));
            let targets = [repo(normal, "App", false)];
            assert_eq!(RepoMatcher::new(&targets).name_for(raw), Some("App"));
        }
    }

    #[test]
    fn display_cwd_converts_gitbash() {
        assert_eq!(display_cwd_with("/c/Code/repo1", true), "C:\\Code\\repo1");
        assert_eq!(display_cwd("C:\\Code\\x"), "C:\\Code\\x");
        assert_eq!(display_cwd("/home/u/x"), "/home/u/x");
        assert_eq!(
            display_cwd_with("/d/projects/app", false),
            "/d/projects/app"
        );
        assert_eq!(display_cwd("/x"), "/x");
    }

    #[test]
    fn parse_title_priority() {
        let base = user("C:\\Code\\a", "Erste Frage");
        let ai = line(json!({"type":"ai-title","aiTitle":"KI 1"}))
            + &line(json!({"type":"ai-title","aiTitle":"KI 2"}));
        let custom = line(json!({"type":"custom-title","customTitle":"Mein Name"}));

        let all = format!("{base}{ai}{custom}");
        assert_eq!(parse(&all).unwrap().title, "Mein Name");
        assert_eq!(parse(&format!("{base}{ai}")).unwrap().title, "KI 2");
        assert_eq!(parse(&base).unwrap().title, "Erste Frage");
        let prompt_only = line(json!({"type":"system","cwd":"C:\\Code\\a"}))
            + &line(json!({"type":"last-prompt","lastPrompt":"/review MR 96"}));
        assert_eq!(parse(&prompt_only).unwrap().title, "/review MR 96");
    }

    #[test]
    fn parse_hides_sessions_without_conversation() {
        // Nur Slash-Befehle wie `/effort`, nie eine Frage: nichts fortzusetzen
        let text = user("C:\\a", "<command-name>/effort</command-name>")
            + &user("C:\\a", "<local-command-stdout>ok</local-command-stdout>");
        assert!(parse(&text).is_none());
    }

    #[test]
    fn parse_skips_meta_user_messages() {
        let text = line(json!({"type":"user","cwd":"C:\\a","isMeta":true,
                "message":{"role":"user","content":"meta"}}))
            + &line(json!({"type":"user","cwd":"C:\\a",
                "message":{"role":"user","content":[{"type":"text","text":"Echte Frage"}]}}));
        assert_eq!(parse(&text).unwrap().title, "Echte Frage");
    }

    #[test]
    fn parse_skips_command_user_messages() {
        let text = user("C:\\a", "<command-name>/model</command-name>")
            + &user("C:\\a", "Bitte  fixen\nzweite Zeile");
        assert_eq!(parse(&text).unwrap().title, "Bitte  fixen zweite Zeile");
    }

    #[test]
    fn parse_last_prompt_and_branch() {
        let text = line(json!({"type":"user","cwd":"C:\\a","gitBranch":"main",
                "message":{"role":"user","content":"x"}}))
            + &line(json!({"type":"last-prompt","lastPrompt":"alt"}))
            + &line(json!({"type":"assistant","gitBranch":"feature/b"}))
            + &line(json!({"type":"assistant","gitBranch":""}))
            + &line(json!({"type":"last-prompt","lastPrompt":"neu"}));
        let s = parse(&text).unwrap();
        assert_eq!(s.last_prompt.as_deref(), Some("neu"));
        assert_eq!(s.git_branch.as_deref(), Some("feature/b"));
        assert_eq!(s.cwd, "C:\\a");
        assert_eq!(s.id, "abc");
        assert_eq!(s.last_activity, 100);
    }

    #[test]
    fn parse_without_cwd_is_none() {
        let text = line(json!({"type":"ai-title","aiTitle":"x"}));
        assert!(parse(&text).is_none());
    }

    #[test]
    fn parse_skips_garbage_lines() {
        let text = user("C:\\a", "Frage")
            + "{kaputt\n"
            + &line(json!({"type":"ai-title","aiTitle":"Titel"}));
        assert_eq!(parse(&text).unwrap().title, "Titel");
    }

    #[test]
    fn parse_ignores_truncated_last_line() {
        let text = user("C:\\a", "Frage")
            + &line(json!({"type":"ai-title","aiTitle":"Titel"}))
            + "{\"type\":\"ai-ti";
        assert_eq!(parse(&text).unwrap().title, "Titel");
    }

    #[test]
    fn parse_tail_starts_mid_utf8() {
        let head = user("C:\\a", "Frage");
        let mut tail = "ä\n".as_bytes()[1..].to_vec();
        tail.extend_from_slice(line(json!({"type":"ai-title","aiTitle":"Ende"})).as_bytes());
        let s = parse_session_bytes("abc", head.as_bytes(), &tail, 1).unwrap();
        assert_eq!(s.title, "Ende");
    }

    #[test]
    fn parse_large_file_head_and_tail() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("1234-abcd.jsonl");
        let mut text = user("C:\\Code\\gross", "Frage");
        let filler = line(json!({"type":"assistant","message":{"content":"x".repeat(1000)}}));
        while text.len() < 600 * 1024 {
            text.push_str(&filler);
        }
        text.push_str(&line(json!({"type":"ai-title","aiTitle":"Am Ende"})));
        std::fs::write(&path, text).unwrap();

        let s = parse_session(&path).unwrap();
        assert_eq!(s.id, "1234-abcd");
        assert_eq!(s.cwd, "C:\\Code\\gross");
        assert_eq!(s.title, "Am Ende");
        assert!(s.last_activity > 0);
    }

    // ── Task 2: Zuordnung, Scan, Suche, Resume ──────────────────────────

    fn repo(path: &str, name: &str, wt: bool) -> RepoInfo {
        let mut r = RepoInfo::new(PathBuf::from(path), "main".to_string(), false, false);
        r.name = name.to_string();
        r.is_linked_worktree = wt;
        r
    }

    fn session(id: &str, cwd: &str, t: i64) -> AiSession {
        AiSession {
            rollout: None,
            id: id.to_string(),
            cwd: cwd.to_string(),
            title: format!("Titel {id}"),
            last_prompt: None,
            git_branch: None,
            last_activity: t,
            work_dirs: Vec::new(),
        }
    }

    fn all(_: &str) -> bool {
        true
    }

    #[test]
    fn assign_subfolder_maps_to_repo() {
        let entries = assign_to_repos(
            vec![session("a", "C:\\Code\\repo1\\src", 1)],
            &[repo("C:\\Code\\repo1", "repo1", false)],
            all,
        );
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].repo_name, "repo1");
        assert_eq!(entries[0].session.id, "a");
    }

    #[test]
    fn assign_component_prefix_only() {
        let entries = assign_to_repos(
            vec![session("a", "C:\\Code\\repo10", 1)],
            &[repo("C:\\Code\\repo1", "repo1", false)],
            all,
        );
        assert!(entries.is_empty());
    }

    #[test]
    fn assign_longest_match_wins() {
        let entries = assign_to_repos(
            vec![session("a", "C:\\Code\\repo1\\wt\\feat", 1)],
            &[
                repo("C:\\Code\\repo1", "repo1", false),
                repo("C:\\Code\\repo1\\wt\\feat", "feat", true),
            ],
            all,
        );
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].repo_name, "feat");
        assert!(entries[0].is_worktree);
    }

    #[cfg(windows)]
    #[test]
    fn assign_matches_gitbash_and_case() {
        let entries = assign_to_repos(
            vec![session("a", "/c/code/REPO1", 1)],
            &[repo("C:\\Code\\repo1", "repo1", false)],
            all,
        );
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn assign_hides_orphans() {
        let entries = assign_to_repos(
            vec![session("a", "C:\\Code\\repo1", 1)],
            &[repo("C:\\Code\\repo1", "repo1", false)],
            |_| false,
        );
        assert!(entries.is_empty());
    }

    #[test]
    fn assign_flat_list_newest_first() {
        let entries = assign_to_repos(
            vec![
                session("a1", "C:\\a", 5),
                session("b1", "C:\\b", 9),
                session("a2", "C:\\a", 7),
            ],
            &[repo("C:\\a", "a", false), repo("C:\\b", "b", false)],
            all,
        );
        let ids: Vec<&str> = entries.iter().map(|e| e.session.id.as_str()).collect();
        assert_eq!(ids, ["b1", "a2", "a1"]);
    }

    #[test]
    fn parse_collects_work_dirs_newest_first() {
        // Gestartet im Worktree-Ordner, dann in den Worktree gewechselt und
        // am Ende wieder zurück (wie Claudes eigener Worktree-Ablauf)
        let text = user("C:\\Code\\worktrees", "Worktree für SW-1 anlegen")
            + &line(json!({"type":"assistant","cwd":"C:\\Code\\worktrees\\app-SW-1"}))
            + &line(json!({"type":"assistant","cwd":"/c/Code/worktrees/app-SW-1/lib"}))
            + &line(json!({"type":"assistant","cwd":"C:\\Code\\worktrees\\app-SW-1"}))
            + &line(json!({"type":"assistant","cwd":"C:\\Code\\worktrees"}));
        let s = parse(&text).unwrap();
        assert_eq!(
            s.cwd, "C:\\Code\\worktrees",
            "Startordner bleibt für --resume"
        );
        let expected_lib = display_cwd("/c/Code/worktrees/app-SW-1/lib");
        assert_eq!(
            s.work_dirs,
            [
                "C:\\Code\\worktrees",
                "C:\\Code\\worktrees\\app-SW-1",
                expected_lib.as_str(),
            ]
        );
    }

    #[test]
    fn assign_uses_newest_work_dir_inside_a_repo() {
        let mut s = session("a", "C:\\Code\\worktrees", 1);
        s.work_dirs = vec![
            "C:\\Code\\worktrees".to_string(),
            "C:\\Code\\worktrees\\app-SW-1\\lib".to_string(),
            "C:\\Code\\worktrees\\app-SW-2".to_string(),
        ];
        let entries = assign_to_repos(
            vec![s],
            &[
                repo("C:\\Code\\worktrees\\app-SW-1", "app-SW-1", true),
                repo("C:\\Code\\worktrees\\app-SW-2", "app-SW-2", true),
            ],
            all,
        );
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].repo_name, "app-SW-1");
        assert_eq!(
            entries[0].session.cwd, "C:\\Code\\worktrees",
            "Fortsetzen weiter im Startordner"
        );
    }

    #[test]
    fn codex_resumes_in_the_assigned_worktree_claude_in_launch_dir() {
        let repos = [
            repo("C:\\Code\\app", "app", false),
            repo("C:\\Code\\worktrees\\app-SW-1", "app-SW-1", true),
        ];
        for (id, want) in [
            (
                "codex:019b1122-aabb-7ccd-8eff-000011112222",
                "C:\\Code\\worktrees\\app-SW-1",
            ),
            ("claude-id", "C:\\Code\\app"),
        ] {
            let mut s = session(id, "C:\\Code\\app", 1);
            s.work_dirs = vec!["C:\\Code\\worktrees\\app-SW-1".to_string()];
            let entries = assign_to_repos(vec![s], &repos, all);
            assert_eq!(entries[0].repo_name, "app-SW-1");
            assert_eq!(entries[0].session.resume_dir(), want, "{id}");
        }
        // Gelöschter Worktree: Codex fällt auf den Startordner zurück
        let mut s = session(
            "codex:019b1122-aabb-7ccd-8eff-000011112222",
            "C:\\Code\\app",
            1,
        );
        s.work_dirs = vec!["C:\\Code\\worktrees\\app-SW-1".to_string()];
        let entries = assign_to_repos(vec![s], &repos, |p| !p.ends_with("SW-1"));
        assert_eq!(entries[0].session.resume_dir(), "C:\\Code\\app");
    }

    #[test]
    fn assign_skips_missing_work_dirs_and_needs_launch_dir() {
        let mut s = session("a", "C:\\Code\\worktrees", 1);
        s.work_dirs = vec![
            "C:\\Code\\worktrees\\weg".to_string(),
            "C:\\Code\\worktrees\\da".to_string(),
        ];
        let repos = [
            repo("C:\\Code\\worktrees\\weg", "weg", true),
            repo("C:\\Code\\worktrees\\da", "da", true),
        ];
        let entries = assign_to_repos(vec![s.clone()], &repos, |p| !p.ends_with("weg"));
        assert_eq!(entries[0].repo_name, "da");
        // Ohne Startordner lässt sich nichts fortsetzen
        let entries = assign_to_repos(vec![s], &repos, |p| p != "C:\\Code\\worktrees");
        assert!(entries.is_empty());
    }

    #[test]
    fn work_dirs_in_finds_all_cwds_newest_first() {
        let text = user("C:\\Code\\worktrees", "x")
            + &line(json!({"type":"assistant","cwd":"C:\\Code\\worktrees\\app \"q\""}))
            + &line(json!({"type":"assistant","cwd":""}))
            + &line(json!({"type":"assistant","cwd":"C:\\Code\\worktrees"}))
            + "{\"cwd\":\"abgeschnit";
        assert_eq!(
            work_dirs_in(text.as_bytes()),
            ["C:\\Code\\worktrees", "C:\\Code\\worktrees\\app \"q\""]
        );
    }

    /// Wie „SW-7561 journale“: Start und Ende im Worktree-Ordner, der
    /// Worktree steht nur in der Mitte der großen Datei.
    #[test]
    fn scan_reads_whole_file_when_head_and_tail_miss_repos() {
        let projects = tempfile::tempdir().unwrap();
        let base = tempfile::tempdir().unwrap();
        let wt = base.path().join("app-SW-1");
        std::fs::create_dir(&wt).unwrap();
        let base_s = base.path().to_string_lossy().into_owned();
        let filler = line(json!({"type":"assistant","cwd":base_s,
            "message":{"content":"x".repeat(1000)}}));
        let mut text = user(&base_s, "Worktree anlegen");
        while text.len() < 400 * 1024 {
            text.push_str(&filler);
        }
        text.push_str(&line(
            json!({"type":"assistant","cwd":wt.to_string_lossy()}),
        ));
        while text.len() < 800 * 1024 {
            text.push_str(&filler);
        }
        let dir = projects.path().join("C--base");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("s1.jsonl"), text).unwrap();
        let repos = [repo(&wt.to_string_lossy(), "app-SW-1", true)];
        let mut cache = SessionCache::default();

        let scan = scan_sessions(projects.path(), &repos, &mut cache);
        assert_eq!(scan.entries.len(), 1);
        assert_eq!(scan.entries[0].repo_name, "app-SW-1");
        assert_eq!(
            scan.entries[0].session.cwd, base_s,
            "Fortsetzen im Startordner"
        );
        // Zweiter Scan aus dem Cache: gleiches Ergebnis
        let again = scan_sessions(projects.path(), &repos, &mut cache);
        assert_eq!(again.entries, scan.entries);
    }

    fn write_session(dir: &Path, rel: &str, cwd: &Path) {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, user(&cwd.to_string_lossy(), "Frage")).unwrap();
    }

    #[test]
    fn scan_ignores_subdirectories() {
        let projects = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        write_session(projects.path(), "C--a/s1.jsonl", work.path());
        write_session(projects.path(), "C--a/s1/subagents/x.jsonl", work.path());
        let repos = [repo(&work.path().to_string_lossy(), "work", false)];
        let mut cache = SessionCache::default();

        let scan = scan_sessions(projects.path(), &repos, &mut cache);
        let ids: Vec<&str> = scan.entries.iter().map(|e| e.session.id.as_str()).collect();
        assert_eq!(ids, ["s1"]);
    }

    #[test]
    fn scan_all_includes_sessions_outside_repos() {
        let projects = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        write_session(projects.path(), "C--a/s1.jsonl", work.path());
        write_session(projects.path(), "C--b/s2.jsonl", other.path());
        let repos = [repo(&work.path().to_string_lossy(), "work", false)];
        let mut cache = SessionCache::default();

        let scan = scan_sessions(projects.path(), &repos, &mut cache);
        assert_eq!(scan.entries.len(), 1);
        assert_eq!(scan.all.len(), 2);
        assert_eq!(scan.all["s2"].title, "Frage");
    }

    #[test]
    fn scan_skips_newer_unusable_copies() {
        use std::{fs, time::SystemTime};
        let projects = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let repos = [repo(&work.path().to_string_lossy(), "work", false)];
        let mut cache = SessionCache::default();
        write_session(projects.path(), "valid/s1.jsonl", work.path());
        let valid = projects.path().join("valid/s1.jsonl");
        File::options()
            .write(true)
            .open(&valid)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH)
            .unwrap();
        write_session(projects.path(), "other/s1.jsonl", projects.path());
        let other = projects.path().join("other/s1.jsonl");
        for text in [
            user(&projects.path().to_string_lossy(), "Outside"),
            user(&work.path().join("deleted").to_string_lossy(), "Deleted")
                + &user(&work.path().to_string_lossy(), "Back"),
        ] {
            fs::write(&other, text).unwrap();
            let scan = scan_sessions(projects.path(), &repos, &mut cache);
            assert_eq!(scan.entries.len(), 1);
            assert_eq!(scan.entries[0].session.title, "Frage");
            assert_eq!(scan.all["s1"].title, "Frage");
            assert_eq!(scan.preview_path("s1"), Some(valid.as_path()));
        }
    }

    #[test]
    fn scan_cache_drops_deleted_files() {
        let projects = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        write_session(projects.path(), "C--a/s1.jsonl", work.path());
        let repos = [repo(&work.path().to_string_lossy(), "work", false)];
        let mut cache = SessionCache::default();

        scan_sessions(projects.path(), &repos, &mut cache);
        assert_eq!(cache.len(), 1);
        std::fs::remove_file(projects.path().join("C--a/s1.jsonl")).unwrap();
        let scan = scan_sessions(projects.path(), &repos, &mut cache);
        assert_eq!(cache.len(), 0);
        assert!(scan.entries.is_empty());
        assert!(scan.all.is_empty());
    }

    #[test]
    fn targets_add_worktrees_outside_repo_list() {
        let mut main = repo("/code/app", "app", false);
        main.worktrees = vec![
            crate::git::WorktreeHead {
                path: PathBuf::from("/code/worktrees/app-feat"),
                branch: Some("feat".to_string()),
            },
            // Steht schon in der Liste: nicht doppelt
            crate::git::WorktreeHead {
                path: PathBuf::from("/code/app-wt"),
                branch: Some("x".to_string()),
            },
        ];
        let listed = repo("/code/app-wt", "app-wt", true);
        let targets = session_targets_with(&[main, listed], |_| true);
        let names: Vec<&str> = targets.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["app", "app-wt", "app-feat"]);
        assert!(targets[2].is_linked_worktree);
        assert_eq!(targets[2].branch, "feat");
    }

    #[test]
    fn scan_finds_sessions_in_worktrees_outside_roots() {
        let projects = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let wt = tempfile::tempdir().unwrap();
        write_session(projects.path(), "C--wt/s1.jsonl", wt.path());
        let mut main = repo(&work.path().to_string_lossy(), "work", false);
        main.worktrees = vec![crate::git::WorktreeHead {
            path: wt.path().to_path_buf(),
            branch: Some("feat".to_string()),
        }];
        let mut cache = SessionCache::default();

        let scan = scan_sessions(projects.path(), &[main], &mut cache);
        assert_eq!(scan.entries.len(), 1);
        assert_eq!(scan.entries[0].repo_path, wt.path());
    }

    #[test]
    fn search_all_words_case_insensitive() {
        let mut s = session("a", "C:\\Code\\pvsmefa", 1);
        s.title = "Login-Bug fixen".to_string();
        s.git_branch = Some("feature/auth".to_string());
        s.last_prompt = Some("bitte Tests ergänzen".to_string());
        let entry = SessionEntry {
            session: s,
            repo_path: PathBuf::from("C:\\Code\\pvsmefa"),
            repo_name: "pvsmefa".to_string(),
            is_worktree: false,
        };
        assert!(session_matches_search(&entry, ""));
        assert!(session_matches_search(&entry, "login AUTH"));
        assert!(session_matches_search(&entry, "pvsmefa"));
        assert!(session_matches_search(&entry, "TESTS"));
        assert!(!session_matches_search(&entry, "login logout"));
    }

    #[test]
    fn matches_words_requires_every_word() {
        assert!(matches_words(&["Alpha", "beta"], " "));
        assert!(matches_words(&["Alpha", "beta"], "alpha BETA"));
        assert!(!matches_words(&["Alpha", "beta"], "alpha gamma"));
    }

    fn profile(args: &[&str], command: Option<&str>) -> AgentProfile {
        AgentProfile {
            id: "claude".to_string(),
            display_name: "Claude Code".to_string(),
            program: "claude".to_string(),
            args: args.iter().map(|a| a.to_string()).collect(),
            command: command.map(str::to_string),
            launch_mode: AgentLaunchMode::Terminal,
            terminal_override: None,
            icon: None,
        }
    }

    #[test]
    fn resume_profile_appends_args() {
        let p = resume_profile(Some(&profile(&["--model", "opus"], None)), "abc");
        assert_eq!(p.args, ["--model", "opus", "--resume", "abc"]);
        assert_eq!(p.program, "claude");
        assert_eq!(p.command, None);
    }

    #[test]
    fn resume_profile_appends_to_command_template() {
        let p = resume_profile(Some(&profile(&[], Some("claude --verbose"))), "abc");
        assert_eq!(p.command.as_deref(), Some("claude --verbose --resume abc"));
        assert!(p.args.is_empty());
    }

    #[test]
    fn new_session_profile_keeps_args_without_resume() {
        let p = new_session_profile(Some(&profile(&["--model", "opus"], None)), Provider::Claude);
        assert_eq!(p.args, ["--model", "opus"]);
        assert_eq!(p.launch_mode, AgentLaunchMode::Terminal);
        let t = new_session_profile(
            Some(&profile(&[], Some("claude --verbose"))),
            Provider::Claude,
        );
        assert_eq!(t.command.as_deref(), Some("claude --verbose"));
        let d = new_session_profile(None, Provider::Claude);
        assert_eq!(d.program, "claude");
        assert!(d.args.is_empty());
    }

    #[test]
    fn resume_profile_default_without_profile() {
        let p = resume_profile(None, "abc");
        assert_eq!(p.id, "claude");
        assert_eq!(p.program, "claude");
        assert_eq!(p.args, ["--resume", "abc"]);
    }
}
