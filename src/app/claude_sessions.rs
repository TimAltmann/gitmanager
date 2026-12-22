//! Ansicht „AI Sessions“: Zustand, Hintergrund-Scan, Live-Status der
//! laufenden Instanzen, Fortsetzen und Terminal-Fokus.

use super::mr_checkout::ide_profile_path;
use super::{MainView, MyApp};
use crate::claude_live::{
    build_open, claude_live_dir, focus_session_window, process_alive, read_live_sessions,
    LiveSession, LiveStatus,
};
use crate::claude_new::{new_session_targets, preselect};
use crate::claude_notify::{
    show_notification, snippet_of, transitions, NotifyKind, Toast, ToastClick,
};
use crate::claude_preview::{
    find_session_file, prepend_history, read_preview, PreviewItem, PREVIEW_ITEMS,
};
use crate::claude_sessions::{
    claude_projects_dir, new_session_profile, resume_profile, scan_sessions, Provider,
    SessionCache, SessionScan,
};
use crate::codex_live::{Snapshot, Targets};
use crate::codex_sessions::{self, CodexCache};
use crate::config::AgentProfile;
use crate::i18n::{tr, tr_fmt};
use crate::ui::claude_sessions::{
    show_claude_sessions, ClaudeSessionActions, SessionFilters, ViewData,
};
use crate::ui::new_claude_session::{show_new_session_contents, DialogOutcome, NewSessionDialog};
use crate::ui::work_week::SessionTarget;
use egui::Ui;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Live-Status neu lesen: sichtbar jede Sekunde, sonst alle 2 s (Kennzahl
/// im Umschalter, Benachrichtigungen).
const LIVE_POLL_VISIBLE: Duration = Duration::from_secs(1);
const LIVE_POLL_HIDDEN: Duration = Duration::from_secs(2);
/// Fehlt `~/.claude/sessions` (Claude nie benutzt), erst nach dieser Pause
/// wieder nachsehen statt alle 2 s.
const LIVE_DIR_MISSING_BACKOFF: Duration = Duration::from_secs(60);
/// Aufgeklappte Vorschau höchstens so oft auf Änderungen prüfen
const PREVIEW_CHECK: Duration = Duration::from_secs(1);

/// Eine laufende Prüfung je Arbeitsverzeichnis, unabhängig vom Live-Poll.
/// Die Anzeige der Session bleibt auch bei langsamen Repos reaktionsfähig.
#[derive(Default)]
struct GitProbe {
    dirty: Option<bool>,
    checked: Option<Instant>,
    pending: Option<Receiver<Option<bool>>>,
}

impl GitProbe {
    fn poll(&mut self, path: &Path, now: Instant, ctx: &egui::Context) -> Option<bool> {
        const INTERVAL: Duration = Duration::from_secs(3);
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return self.dirty,
                result => self.dirty = result.ok().flatten(),
            }
            self.pending = None;
            self.checked = Some(now);
            ctx.request_repaint_after(INTERVAL);
        }
        if self
            .checked
            .is_none_or(|last| now.duration_since(last) >= INTERVAL)
        {
            let (tx, rx) = mpsc::channel();
            self.pending = Some(rx);
            let path = path.to_owned();
            let ctx = ctx.clone();
            rayon::spawn(move || {
                let dirty = std::panic::catch_unwind(|| crate::git::dirty_at(&path))
                    .ok()
                    .flatten();
                let _ = tx.send(dirty);
                ctx.request_repaint();
            });
        }
        self.dirty
    }
}

// Windows kann die Schreibzeit bis zum Schließen des Handles beibehalten.
type PreviewStamp = (std::time::SystemTime, u64);

/// Stand einer geladenen Vorschau.
pub(super) struct PreviewMeta {
    file: Option<PathBuf>,
    stamp: Option<PreviewStamp>,
    /// Letzte Prüfung (`None`: noch nie)
    checked: Option<Instant>,
    /// Nummer der laufenden Prüfung im Hintergrund. Ein Ergebnis mit anderer
    /// Nummer stammt von vor dem Zu- und wieder Aufklappen und wird verworfen.
    inflight: Option<u64>,
}

/// Ergebnis einer Vorschau-Prüfung aus dem Hintergrund. `items` ist `None`,
/// wenn sich die Datei nicht geändert hat.
struct PreviewUpdate {
    id: String,
    file: Option<PathBuf>,
    stamp: Option<PreviewStamp>,
    items: Option<Vec<PreviewItem>>,
}

/// Sucht die Session-Datei (falls noch unbekannt) und liest die Vorschau nur,
/// wenn sich die Datei seit `old_stamp` geändert hat. Läuft im Hintergrund:
/// Ordnersuche und JSON-Parsen bremsen sonst die Oberfläche.
fn check_preview(
    id: String,
    file: Option<PathBuf>,
    old_stamp: Option<PreviewStamp>,
    have_items: bool,
) -> PreviewUpdate {
    let Some(path) = &file else {
        return PreviewUpdate {
            id,
            file,
            stamp: None,
            items: Some(Vec::new()),
        };
    };
    let stamp = std::fs::metadata(path)
        .and_then(|m| Ok((m.modified()?, m.len())))
        .ok();
    let items = if stamp.is_some() && stamp == old_stamp && have_items {
        None
    } else {
        Some(read_preview(path, PREVIEW_ITEMS).unwrap_or_default())
    };
    PreviewUpdate {
        id,
        file,
        stamp,
        items,
    }
}

/// Fertig formulierte Benachrichtigung; die Vorschau der letzten Antwort
/// liest erst der Hintergrund-Thread (`session_id`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct NoticeText {
    pub(super) toast: Toast,
    pub(super) pid: u32,
    pub(super) session_id: String,
}
/// Frühestens so oft neu scannen, wenn sich die offenen Sessions ändern
const RESCAN_ON_LIVE_CHANGE: Duration = Duration::from_secs(5);
/// Längste Pause zwischen Suchläufen nach ungelösten Codex-Sperren.
const CODEX_RETRY_MAX: Duration = Duration::from_secs(60);

struct LivePoll {
    claude: Option<Vec<LiveSession>>,
    // Vor dem ersten Session-Scan laufen nur die Claude-Benachrichtigungen.
    includes_codex: bool,
    codex: Option<Snapshot>,
}

/// Zustand der Ansicht (nicht gespeichert).
pub(super) struct ClaudeViewState {
    pub(super) scan: SessionScan,
    /// Position im aktuellen Scan für Arbeitswoche und Session-Zähler.
    entry_by_id: HashMap<String, usize>,
    pub(super) scanning: bool,
    /// Laufende Verzeichnisprüfung vor dem ersten automatischen Scan.
    dir_probe: Option<Receiver<bool>>,
    /// Session-Scan für die Repo-Karten oder die Session-Ansicht gestartet.
    pub(super) scanned_once: bool,
    /// Zählt gestartete Scans; ein Ergebnis gilt nur für den neuesten
    pub(super) scan_generation: u64,
    last_scan_start: Option<Instant>,
    /// Offene Sessions haben sich geändert, der Neu-Scan steht noch aus
    /// (lief gerade einer oder war gedrosselt)
    rescan_pending: bool,
    codex_retry_interval: Duration,
    /// Offene Codex-Sperren, die auch der Scan mit längster Pause nicht
    /// auflösen konnte. Erst bei geänderten Sperren wieder suchen.
    codex_gave_up: Option<(bool, Vec<String>)>,
    /// Nur das Ergebnis des letzten Klicks darf den Fokus ändern.
    focus_rx: Option<Receiver<Option<isize>>>,
    git_probes: HashMap<PathBuf, GitProbe>,
    pub(super) search: String,
    filters: SessionFilters,
    cache: Arc<Mutex<(SessionCache, CodexCache)>>,
    tx: Sender<(u64, SessionScan)>,
    rx: Receiver<(u64, SessionScan)>,
    /// Laufende Instanzen (sortiert: wartet, arbeitet, fertig)
    pub(super) live: Vec<LiveSession>,
    pub(super) live_inflight: bool,
    pub(super) last_live_poll: Option<Instant>,
    // Claude-spezifische Benachrichtigungen und Terminal-PIDs getrennt halten.
    pub(super) codex: Arc<Snapshot>,
    codex_checked: bool,
    targets: Arc<Targets>,
    live_tx: Sender<LivePoll>,
    live_rx: Receiver<LivePoll>,
    /// Bis dann nicht abfragen: Sessions-Ordner fehlte
    live_backoff_until: Option<Instant>,
    /// Offener Dialog für eine neue Claude- oder Codex-Session
    pub(super) new_dialog: Option<NewSessionDialog>,
    /// Aufgeklappte Vorschauen (Session-IDs)
    pub(super) expanded: HashSet<String>,
    pub(super) previews: HashMap<String, Vec<PreviewItem>>,
    preview_meta: HashMap<String, PreviewMeta>,
    /// Laufende Nummer der Vorschau-Prüfungen
    preview_seq: u64,
    preview_tx: Sender<(u64, PreviewUpdate)>,
    preview_rx: Receiver<(u64, PreviewUpdate)>,
    /// Noch zu zeigende Benachrichtigungen
    pub(super) outbox: Vec<NoticeText>,
    /// PID aus einem Klick auf eine Benachrichtigung
    notify_click_tx: Sender<(u32, ToastClick)>,
    notify_click_rx: Receiver<(u32, ToastClick)>,
}

impl ClaudeViewState {
    pub(super) fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let (live_tx, live_rx) = mpsc::channel();
        let (notify_click_tx, notify_click_rx) = mpsc::channel();
        let (preview_tx, preview_rx) = mpsc::channel();
        Self {
            scan: SessionScan::default(),
            entry_by_id: HashMap::new(),
            scanning: false,
            dir_probe: None,
            scanned_once: false,
            scan_generation: 0,
            last_scan_start: None,
            rescan_pending: false,
            codex_retry_interval: RESCAN_ON_LIVE_CHANGE,
            codex_gave_up: None,
            focus_rx: None,
            git_probes: HashMap::new(),
            search: String::new(),
            filters: SessionFilters::default(),
            cache: Arc::default(),
            tx,
            rx,
            live: Vec::new(),
            live_inflight: false,
            last_live_poll: None,
            codex: Arc::default(),
            codex_checked: false,
            targets: Arc::default(),
            live_tx,
            live_rx,
            live_backoff_until: None,
            new_dialog: None,
            expanded: HashSet::new(),
            previews: HashMap::new(),
            preview_meta: HashMap::new(),
            preview_seq: 0,
            preview_tx,
            preview_rx,
            outbox: Vec::new(),
            notify_click_tx,
            notify_click_rx,
        }
    }

    /// Sessions in Repos plus offene außerhalb davon (für den Umschalter).
    pub(super) fn session_count(&self) -> usize {
        let extra = self
            .live_sessions()
            .filter(|l| !self.entry_by_id.contains_key(&l.session_id))
            .count();
        self.scan.entries.len() + extra
    }

    pub(super) fn session_target(&self, id: &str) -> Option<SessionTarget<'_>> {
        if let Some(live) = self.live_sessions().find(|live| live.session_id == id) {
            return Some(SessionTarget::Open(live));
        }
        let index = *self.entry_by_id.get(id)?;
        if self.resume_blocked(id) {
            return None;
        }
        Some(SessionTarget::Resume(&self.scan.entries[index]))
    }

    /// Scan und Live-Abfrage laufen parallel. Eine bekannte Sperre wird
    /// erst mit dem nächsten Poll nach dem Scan zur Live-Session.
    fn resume_blocked(&self, id: &str) -> bool {
        Provider::from_key(id) == Provider::Codex
            && (!self.codex_checked || self.codex.writer_locked(id))
    }

    pub(super) fn live_sessions(&self) -> impl Iterator<Item = &LiveSession> {
        self.live.iter().chain(&self.codex.live)
    }

    /// Offene Claude- und Codex-Sessions mit ihrem Repo-Ordner als `cwd`
    /// (Prüfung vor dem Entfernen eines Worktrees).
    pub(super) fn live_by_repo(&self) -> Vec<LiveSession> {
        self.live_sessions()
            .map(|l| LiveSession {
                cwd: l.repo_dir(&self.scan).to_string_lossy().into_owned(),
                ..l.clone()
            })
            .collect()
    }

    /// Startordner und Repo-Ordner der offenen Sessions (für „läuft dort
    /// eine Session?“ vor dem Entfernen eines Worktrees).
    pub(super) fn live_any_place(&self) -> Vec<LiveSession> {
        let mut all: Vec<LiveSession> = self.live_sessions().cloned().collect();
        all.extend(self.live_by_repo());
        all
    }

    /// Offene Sessions, die auf eine Antwort warten.
    pub(super) fn waiting_count(&self) -> usize {
        self.live_sessions()
            .filter(|l| l.status == LiveStatus::Waiting)
            .count()
    }
}

/// Nur im Worker prüfen, da beide Ordner auf Netzlaufwerken liegen können.
fn ai_dirs_exist() -> bool {
    claude_projects_dir().is_some()
        || codex_sessions::codex_home().is_some_and(|home| home.join("sessions").is_dir())
}

impl MyApp {
    /// Startet einen Session-Scan im Hintergrund über die aktuellen Repos.
    pub(super) fn start_claude_scan(&mut self) {
        self.claude.scanning = true;
        self.claude.rescan_pending = false;
        self.claude.scan_generation += 1;
        self.claude.last_scan_start = Some(Instant::now());
        let generation = self.claude.scan_generation;
        let repos = self.repos.clone();
        let cache = Arc::clone(&self.claude.cache);
        let tx = self.claude.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
            let mut scan = claude_projects_dir()
                .map(|dir| scan_sessions(&dir, &repos, &mut cache.0))
                .unwrap_or_default();
            if let Some(home) = codex_sessions::codex_home() {
                codex_sessions::merge(&home, &repos, &mut cache.1, &mut scan);
            }
            drop(cache);
            let _ = tx.send((generation, scan));
            ctx.request_repaint();
        });
    }

    /// Initialer Scan für Repo-Karten und AI Sessions.
    pub(super) fn ensure_claude_scan(&mut self) {
        if !self.claude.scanned_once {
            self.claude.dir_probe = None;
            self.claude.scanned_once = true;
            self.claude.live_backoff_until = None;
            self.start_claude_scan();
        }
    }

    /// Schon für die ersten Repo-Karten die Codex-Rollouts ermitteln.
    /// Ohne Claude- und Codex-Ordner erst beim Öffnen von AI Sessions.
    pub(super) fn claude_after_scan(&mut self) {
        if self.claude.scanned_once {
            self.start_claude_scan();
        } else if !self.repos.is_empty() && self.claude.dir_probe.is_none() {
            let (tx, rx) = mpsc::channel();
            self.claude.dir_probe = Some(rx);
            let ctx = self.ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(ai_dirs_exist());
                ctx.request_repaint();
            });
        }
    }

    pub(super) fn apply_claude_result(&mut self, scan: SessionScan) {
        // Bei Dateiwechsel auch ausstehende Vorschauen der alten Version
        // verwerfen. Ein nachträglich gefundener Vorfahr ändert den Zeitstempel
        // der aktuellen Datei nicht.
        for id in &self.claude.expanded {
            let old = &self.claude.scan;
            if old.preview_path(id) != scan.preview_path(id)
                || old.codex_history.get(id) != scan.codex_history.get(id)
            {
                self.claude.preview_meta.remove(id);
                self.claude.previews.remove(id);
            }
        }
        self.claude.targets = Arc::new(Targets::from_scan(&scan));
        self.claude.entry_by_id = scan
            .entries
            .iter()
            .enumerate()
            .map(|(index, entry)| (entry.session.id.clone(), index))
            .collect();
        self.claude.scan = scan;
        self.work_week.invalidate();
        self.claude.live_backoff_until = None;
        self.claude.scanning = false;
    }

    /// Wird der Live-Status überhaupt abgefragt? Vor dem ersten Scan nur
    /// für Benachrichtigungen, und nicht, solange der Sessions-Ordner fehlt.
    fn live_polling_active(&self, now: Instant) -> bool {
        (self.claude.scanned_once || self.config.claude_notify)
            && self.claude.live_backoff_until.is_none_or(|t| now >= t)
    }

    /// Ist eine neue Live-Abfrage fällig?
    pub(super) fn live_poll_due(&self, now: Instant) -> bool {
        if self.claude.live_inflight || !self.live_polling_active(now) {
            return false;
        }
        let interval = self.live_poll_interval();
        self.claude
            .last_live_poll
            .is_none_or(|last| now.duration_since(last) >= interval)
    }

    /// Abstand der Live-Abfragen: kürzer, solange die Ansicht offen ist.
    fn live_poll_interval(&self) -> Duration {
        if self.window_visible && self.main_view == MainView::ClaudeSessions {
            LIVE_POLL_VISIBLE
        } else {
            LIVE_POLL_HIDDEN
        }
    }

    fn start_live_poll(&mut self) {
        self.claude.live_inflight = true;
        self.claude.last_live_poll = Some(Instant::now());
        let tx = self.claude.live_tx.clone();
        let state = self.claude.scanned_once.then(|| {
            (
                Arc::clone(&self.claude.codex),
                Arc::clone(&self.claude.targets),
            )
        });
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let live = claude_live_dir()
                .filter(|dir| dir.is_dir())
                .map(|dir| read_live_sessions(&dir, process_alive));
            let includes_codex = state.is_some();
            let codex = state.and_then(|(previous, targets)| {
                previous.poll(&codex_sessions::codex_home()?, &targets)
            });
            let _ = tx.send(LivePoll {
                claude: live,
                includes_codex,
                codex,
            });
            // Sonst läge der Stand bis zum nächsten Abfrage-Takt im Kanal
            ctx.request_repaint();
        });
    }

    fn apply_live_poll(&mut self, poll: LivePoll) {
        // Bei Lesefehlern bekannte Sperren behalten und erst nach einer
        // erfolgreichen Prüfung wieder „Fortsetzen“ anbieten.
        self.claude.codex_checked = poll.codex.is_some();
        if let Some(snapshot) = poll.codex {
            if snapshot.changed(&self.claude.codex) {
                self.claude.rescan_pending = true;
                self.claude.codex_retry_interval = RESCAN_ON_LIVE_CHANGE;
                self.claude.codex_gave_up = None;
            }
            self.claude.codex = Arc::new(snapshot);
        }
        self.apply_live_result(poll.claude);
        if self.claude.codex_checked || (self.claude.scanned_once && !poll.includes_codex) {
            self.claude.live_backoff_until = None;
        }
    }

    /// Neuer Live-Stand. Kommt eine Session dazu oder fällt weg, wird
    /// (gedrosselt) neu gescannt: Titel neuer Sessions, geschlossene wandern
    /// in die Liste. Benachrichtigt auch bei offenem GitManager.
    pub(super) fn apply_live_result(&mut self, live: Option<Vec<LiveSession>>) {
        self.claude.live_inflight = false;
        self.claude.live_backoff_until = live
            .is_none()
            .then(|| Instant::now() + LIVE_DIR_MISSING_BACKOFF);
        let live = live.unwrap_or_default();
        let ids = |v: &[LiveSession]| -> HashSet<String> {
            v.iter().map(|l| l.session_id.clone()).collect()
        };
        if ids(&live) != ids(&self.claude.live) {
            // Merken: auch wenn jetzt nicht gescannt werden darf, holt eine
            // spätere Abfrage den Scan nach
            self.claude.rescan_pending = true;
        }
        let notices = transitions(&self.claude.live, &live);
        self.claude.live = live;
        if self.config.claude_notify && !notices.is_empty() {
            self.queue_notices(&notices);
        }
        if !self.claude.scanned_once || self.claude.scanning {
            return;
        }
        let elapsed = self
            .claude
            .last_scan_start
            .map_or(Duration::MAX, |t| t.elapsed());
        if self.claude.rescan_pending && elapsed >= RESCAN_ON_LIVE_CHANGE {
            self.start_claude_scan();
        } else if let Some(key) = self
            .claude
            .codex
            .discovery_key()
            .filter(|key| self.claude.codex_gave_up.as_ref() != Some(key))
        {
            if elapsed < self.claude.codex_retry_interval {
                return;
            }
            // Auch Subagenten und fremde Repos halten Sperren. Solange sich
            // die Sperren nicht ändern, zunehmend seltener nachsehen und nach
            // dem Versuch mit der längsten Pause ganz aufhören.
            if self.claude.codex_retry_interval >= CODEX_RETRY_MAX {
                self.claude.codex_gave_up = Some(key);
            }
            self.claude.codex_retry_interval =
                (self.claude.codex_retry_interval * 2).min(CODEX_RETRY_MAX);
            self.start_claude_scan();
        }
    }

    /// Holt fertige Scans und Live-Stände ab und startet fällige Abfragen.
    pub(super) fn poll_claude(&mut self, ctx: &egui::Context) {
        if let Some(rx) = self.claude.dir_probe.take() {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => self.claude.dir_probe = Some(rx),
                Ok(true) if !self.repos.is_empty() => self.ensure_claude_scan(),
                _ => {}
            }
        }
        if let Some(rx) = self.claude.focus_rx.take() {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => self.claude.focus_rx = Some(rx),
                Ok(Some(hwnd)) if crate::claude_live::focus_codex_window(hwnd) => {}
                _ => self.set_status(tr(self.config.language, "claude_focus_failed")),
            }
        }
        while let Ok((generation, scan)) = self.claude.rx.try_recv() {
            if generation == self.claude.scan_generation {
                self.apply_claude_result(scan);
            }
        }
        while let Ok(poll) = self.claude.live_rx.try_recv() {
            self.apply_live_poll(poll);
        }
        for n in std::mem::take(&mut self.claude.outbox) {
            let tx = self.claude.notify_click_tx.clone();
            let ctx = ctx.clone();
            let file = self
                .claude
                .scan
                .preview_path(&n.session_id)
                .map(Path::to_owned);
            // Letzte Antwort aus der Session-Datei: Dateizugriff nicht im UI-Thread
            std::thread::spawn(move || {
                let mut toast = n.toast;
                toast.snippet = file
                    .or_else(|| find_session_file(&claude_projects_dir()?, &n.session_id))
                    .and_then(|f| read_preview(&f, PREVIEW_ITEMS).ok())
                    .and_then(|items| snippet_of(&items));
                let pid = n.pid;
                show_notification(toast, move |click| {
                    let _ = tx.send((pid, click));
                    ctx.request_repaint();
                });
            });
        }
        while let Ok((pid, click)) = self.claude.notify_click_rx.try_recv() {
            match click {
                ToastClick::Terminal => {
                    // Nur solange die Session noch läuft: ein später
                    // angeklickter Toast träfe sonst einen neu vergebenen PID.
                    // Klappt das Fokussieren nicht, blinkt wenigstens das
                    // Terminal in der Taskleiste.
                    if self.claude.live.iter().any(|l| l.pid == pid) {
                        let _ = focus_session_window(pid);
                    }
                }
                ToastClick::Show => {
                    // Über `set_main_view`: der erste Wechsel in die Ansicht
                    // startet den Session-Scan
                    self.set_main_view(MainView::ClaudeSessions);
                    self.show_main_window(ctx);
                }
            }
        }
        if self.live_poll_due(Instant::now()) {
            self.start_live_poll();
        }
        if self.claude.scanning {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else if self.live_polling_active(Instant::now()) {
            ctx.request_repaint_after(self.live_poll_interval());
        }
    }

    /// Benachrichtigungen mit Session-Titel und Ort formulieren.
    fn queue_notices(&mut self, notices: &[crate::claude_notify::Notice]) {
        let lang = self.config.language;
        let open = build_open(&self.claude.live, &self.claude.scan);
        for n in notices {
            let (key, attr_key) = match n.kind {
                NotifyKind::Waiting => ("claude_notify_waiting", "claude_notify_attr_waiting"),
                NotifyKind::Done => ("claude_notify_done", "claude_notify_attr_done"),
            };
            let session = open.iter().find(|o| o.live.session_id == n.session_id);
            let place = session.map_or_else(|| n.cwd.clone(), |o| o.place.clone());
            // „fertig nach 4m 12s · repo · branch“
            let mut attribution = match n.busy_ms {
                Some(ms) => tr_fmt(
                    lang,
                    &format!("{attr_key}_after"),
                    &[&crate::ui::claude_anim::format_elapsed(ms)],
                ),
                None => tr(lang, attr_key),
            };
            attribution.push_str(&format!(" · {place}"));
            if let Some(branch) = session.and_then(|o| o.branch.as_deref()) {
                attribution.push_str(&format!(" · {branch}"));
            }
            self.claude.outbox.push(NoticeText {
                toast: Toast {
                    kind: n.kind,
                    header: tr(lang, "view_claude"),
                    title: session.map_or_else(|| place.clone(), |o| o.title.clone()),
                    snippet: None,
                    status: tr(lang, key),
                    attribution,
                    button_terminal: tr(lang, "claude_notify_btn_terminal"),
                    button_show: tr(lang, "claude_notify_btn_show"),
                },
                pid: n.pid,
                session_id: n.session_id.clone(),
            });
        }
    }

    /// Aufgeklappte Vorschauen im Hintergrund laden bzw. bei geänderter
    /// Datei neu lesen; zugeklappte verwerfen.
    pub(super) fn refresh_previews(&mut self, now: Instant, ctx: &egui::Context) {
        let claude = &mut self.claude;
        let expanded = &claude.expanded;
        claude.previews.retain(|id, _| expanded.contains(id));
        claude.preview_meta.retain(|id, _| expanded.contains(id));
        while let Ok((seq, u)) = claude.preview_rx.try_recv() {
            // Inzwischen zugeklappt (oder zu- und wieder aufgeklappt): verwerfen
            let Some(meta) = claude
                .preview_meta
                .get_mut(&u.id)
                .filter(|m| m.inflight == Some(seq))
            else {
                continue;
            };
            meta.inflight = None;
            meta.file = u.file;
            meta.stamp = u.stamp;
            if let Some(mut items) = u.items {
                if let Some(history) = claude.scan.codex_history.get(&u.id) {
                    prepend_history(&mut items, history);
                }
                claude.previews.insert(u.id, items);
            }
        }
        for id in &claude.expanded {
            let meta = claude
                .preview_meta
                .entry(id.clone())
                .or_insert(PreviewMeta {
                    file: None,
                    stamp: None,
                    checked: None,
                    inflight: None,
                });
            let fresh = meta
                .checked
                .is_some_and(|t| now.duration_since(t) < PREVIEW_CHECK);
            if meta.inflight.is_some() || fresh {
                continue;
            }
            meta.checked = Some(now);
            claude.preview_seq += 1;
            let seq = claude.preview_seq;
            meta.inflight = Some(seq);
            let file = claude
                .scan
                .preview_path(id)
                .map(Path::to_owned)
                .or_else(|| meta.file.clone());
            let stamp = if meta.file == file { meta.stamp } else { None };
            let id = id.clone();
            let have_items = claude.previews.contains_key(&id);
            let tx = claude.preview_tx.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let file = file.or_else(|| {
                    if Provider::from_key(&id) == Provider::Claude {
                        find_session_file(&claude_projects_dir()?, &id)
                    } else {
                        None
                    }
                });
                let update = check_preview(id, file, stamp, have_items);
                let _ = tx.send((seq, update));
                ctx.request_repaint();
            });
        }
    }

    pub(super) fn show_claude_view(&mut self, ui: &mut Ui) {
        let now = Instant::now();
        self.refresh_previews(now, ui.ctx());
        let mut actions = ClaudeSessionActions::default();
        let mut live: Vec<_> = self.claude.live_sessions().cloned().collect();
        crate::claude_live::sort_live(&mut live);
        let mut open = build_open(&live, &self.claude.scan);
        let probes = &mut self.claude.git_probes;
        probes.retain(|dir, _| open.iter().any(|o| o.work_dir() == dir));
        for o in &mut open {
            let dir = o.work_dir();
            let profile = ide_profile_path(&self.config, &self.repos, dir, None);
            o.dirty = probes
                .entry(dir.to_owned())
                .or_default()
                .poll(dir, now, ui.ctx());
            o.profile_path = Some(profile);
        }
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        let data = ViewData {
            open: &open,
            entries: &self.claude.scan.entries,
            // Vor dem ersten Repo-Scan gäbe es noch nichts zuzuordnen
            scanning: self.claude.scanning || self.git_busy.scans_repos(),
            config: &self.config,
            now_ms,
            expanded: &self.claude.expanded,
            previews: &self.claude.previews,
        };
        show_claude_sessions(
            ui,
            &data,
            &mut self.claude.search,
            &mut self.claude.filters,
            &mut actions,
        );
        self.apply_claude_actions(actions);
    }

    /// Klicks der Ansicht ausführen.
    pub(super) fn apply_claude_actions(&mut self, actions: ClaudeSessionActions) {
        if let Some(full_paths) = actions.full_paths {
            self.config.ai_full_paths = full_paths;
            self.sync_settings_draft(|draft, cfg| draft.ai_full_paths = cfg.ai_full_paths);
            self.save_config();
        }
        if let Some(id) = actions.toggle_preview {
            if !self.claude.expanded.remove(&id) {
                self.claude.expanded.insert(id);
            }
        }
        if let Some(id) = actions.toggle_favorite {
            self.config.toggle_favorite_session(&id);
            self.save_config();
        }
        let resume = actions.resume.filter(|entry| {
            let blocked = self.claude.resume_blocked(&entry.session.id);
            if blocked {
                self.set_status(tr(self.config.language, "codex_resume_blocked"));
            }
            !blocked
        });
        if let Some(entry) = resume {
            self.record_usage(&entry.repo_path, super::UsageType::Open);
            let session = entry.session;
            let agent_id = Provider::from_key(&session.id).agent_id();
            let profile = self.config.agents.iter().find(|a| a.id == agent_id);
            self.spawn_agent(
                resume_profile(profile, &session.id),
                Path::new(session.resume_dir()),
            );
        }
        if let Some((base, relative)) = actions.toggle_favorite_solution {
            self.config.toggle_favorite_solution(&base, &relative);
            self.save_config();
        }
        if let Some((dir, ide_id, file)) = actions.ide_open {
            // Datei kommt aus dem Solution-Menü der Ansicht; IDE aus dem
            // Profil des Repos bzw. bei einem Worktree des Basis-Klons
            let profile = ide_profile_path(&self.config, &self.repos, &dir, None);
            self.open_ide_in(&dir, &profile, &ide_id, &file);
        }
        if let Some(path) = actions.shell_open {
            self.open_shell(&path);
        }
        if let Some(path) = actions.explorer_open {
            self.open_explorer(&path);
        }
        if let Some(key) = actions.focus_codex {
            let (tx, rx) = mpsc::channel();
            self.claude.focus_rx = Some(rx);
            let ctx = self.ctx.clone();
            std::thread::spawn(move || {
                let window = crate::codex_live::terminal_window(&key);
                let _ = tx.send(window);
                ctx.request_repaint();
            });
        }
        if let Some(pid) = actions.focus {
            self.claude.focus_rx = None;
            // Im UI-Thread: nur der Vordergrund-Prozess darf den Fokus abgeben
            if !focus_session_window(pid) {
                self.set_status(tr(self.config.language, "claude_focus_failed"));
            }
        }
    }

    /// Statuszeile der Ansicht (ohne Statusmeldung).
    pub(super) fn claude_status_line(&self) -> String {
        let lang = self.config.language;
        if self.claude.scanning && self.claude.scan.entries.is_empty() {
            return tr(lang, "claude_scanning");
        }
        tr_fmt(
            lang,
            "claude_status",
            &[
                &(self.claude.live.len() + self.claude.codex.live.len()).to_string(),
                &self.claude.session_count().to_string(),
            ],
        )
    }

    /// Repos und Worktrees mit dem Standard-Ordner bzw. dem zuletzt
    /// benutzten Repo als Vorauswahl.
    pub(super) fn open_new_session_dialog(&mut self, provider: Provider) {
        if provider.active_profile(&self.config).is_none() {
            return;
        }
        let default_dir = self.config.claude_default_dir_path();
        let targets = new_session_targets(&self.repos, default_dir.as_deref());
        if targets.is_empty() {
            self.set_status(tr(self.config.language, "claude_new_no_folders"));
            return;
        }
        let selected = preselect(&targets, default_dir.as_deref(), &self.config.repo_usage);
        self.claude.new_dialog = Some(NewSessionDialog::new(provider, targets, selected));
    }

    pub(super) fn show_new_session_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.claude.new_dialog.take() else {
            return;
        };
        // Die Agentenauswahl kann sich bei offenem Dialog ändern.
        let Some(profile) = dialog.provider.active_profile(&self.config) else {
            return;
        };
        let lang = self.config.language;
        let mut open = true;
        let mut outcome = DialogOutcome::None;
        egui::Window::new(tr_fmt(
            lang,
            "new_session_label",
            &[dialog.provider.label()],
        ))
        .id(egui::Id::unique((
            "new_session_dialog",
            dialog.provider.agent_id(),
        )))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_width(520.0);
            outcome = show_new_session_contents(ui, &mut dialog, lang);
        });
        match outcome {
            DialogOutcome::Start(path) => {
                let agent = new_session_profile(Some(profile), dialog.provider);
                self.start_new_session(agent, path);
            }
            DialogOutcome::Cancel => {}
            DialogOutcome::None if open => self.claude.new_dialog = Some(dialog),
            DialogOutcome::None => {}
        }
    }

    fn start_new_session(&mut self, agent: AgentProfile, path: PathBuf) {
        self.record_usage(&path, super::UsageType::Open);
        if self.config.folder_files.is_empty() {
            self.spawn_agent(agent, &path);
            return;
        }
        // Der Agent soll die Dateien schon beim Start vorfinden. Auch bei
        // langsamen Netzlaufwerken bleibt die Oberfläche dabei bedienbar.
        let templates = self.config.folder_files.clone();
        let tx = self.scan_tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let files = crate::config::write_folder_files(&templates, &path);
            let _ = tx.send(super::ScanResult::SessionReady { agent, path, files });
            ctx.request_repaint();
        });
    }

    /// Zusatz für die Statusmeldung, wenn der Worker Vorlagen angelegt hat oder Fehler meldet.
    pub(super) fn folder_files_message(
        &self,
        res: crate::config::FolderFilesResult,
    ) -> Option<String> {
        let lang = self.config.language;
        let mut parts = Vec::new();
        if !res.written.is_empty() {
            parts.push(tr_fmt(
                lang,
                "folder_files_written",
                &[&res.written.join(", ")],
            ));
        }
        for (path, err) in &res.failed {
            parts.push(tr_fmt(lang, "folder_files_failed", &[path, err]));
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::test_app;
    use super::super::{MainView, ScanResult};
    use super::*;
    use crate::claude_sessions::{AiSession, SessionEntry};

    #[test]
    fn new_claude_dialog_preselects_default_dir_and_lists_repos() {
        let mut app = test_app();
        let repo =
            |p: &str| crate::git::RepoInfo::new(PathBuf::from(p), "main".into(), false, false);
        app.repos = vec![repo("/dev/a"), repo("/dev/b")];
        app.config.claude_default_dir = Some("/dev/b".into());
        app.open_new_session_dialog(Provider::Claude);
        let d = app.claude.new_dialog.as_ref().expect("Dialog offen");
        assert_eq!(d.targets.len(), 2);
        assert_eq!(d.selected, Some(1));

        app.claude.new_dialog = None;
        app.config.claude_default_dir = Some("/home/me/play".into());
        app.open_new_session_dialog(Provider::Claude);
        let d = app.claude.new_dialog.as_ref().expect("Dialog offen");
        assert_eq!(
            d.targets.len(),
            3,
            "Standard-Ordner außerhalb als eigener Eintrag"
        );
        assert_eq!(d.selected, Some(0));
    }

    #[test]
    fn new_codex_session_uses_its_own_profile_and_tracks_selection() {
        let mut app = test_app();
        let dir = tempfile::tempdir().unwrap();
        app.config.active_agent_ids = vec!["claude".into(), "codex".into()];
        let codex = app
            .config
            .agents
            .iter_mut()
            .find(|a| a.id == "codex")
            .unwrap();
        codex.program = "custom-codex".into();
        codex.args = vec!["--model".into(), "test".into()];
        app.config.claude_default_dir = Some(dir.path().display().to_string());
        app.config.folder_files = vec![crate::config::FolderFile {
            path: "setup.txt".into(),
            content: "ready".into(),
        }];
        app.open_new_session_dialog(Provider::Codex);
        let dialog = app.claude.new_dialog.as_ref().unwrap();
        assert_eq!(dialog.provider, Provider::Codex);
        assert_eq!(dialog.effective_selection(), Some(0));

        let ctx = egui::Context::default();
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        ctx.run_ui(input, |ui| app.show_new_session_dialog(ui.ctx()))
            .drop_without_applying_deltas();
        // Auftrag vor dem tatsächlichen Terminalstart abfangen.
        let ScanResult::SessionReady { agent, path, files } =
            app.scan_rx.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!("Session fehlt")
        };
        assert_eq!(agent.program, "custom-codex");
        assert_eq!(agent.args, ["--model", "test"]);
        assert_eq!(path, dir.path());
        assert_eq!(files.written, ["setup.txt"]);
        assert_eq!(
            std::fs::read_to_string(path.join("setup.txt")).unwrap(),
            "ready"
        );

        app.open_new_session_dialog(Provider::Codex);
        app.config.toggle_agent_active("codex");
        app.show_new_session_dialog(&ctx);
        assert!(app.claude.new_dialog.is_none());
        app.open_new_session_dialog(Provider::Codex);
        assert!(app.claude.new_dialog.is_none());
    }

    #[test]
    fn new_claude_session_writes_folder_files_if_missing() {
        let mut app = test_app();
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(app.folder_files_message(Default::default()), None);
        app.config.folder_files = vec![crate::config::FolderFile {
            path: "dev_config.xml".to_string(),
            content: "<vorlage/>".to_string(),
        }];
        let claude = app
            .config
            .agents
            .iter()
            .find(|a| a.id == "claude")
            .unwrap()
            .clone();
        let mut start = || {
            app.start_new_session(claude.clone(), dir.path().to_path_buf());
            let ScanResult::SessionReady { files, .. } =
                app.scan_rx.recv_timeout(Duration::from_secs(5)).unwrap()
            else {
                panic!("Session fehlt")
            };
            app.folder_files_message(files)
        };
        assert!(start().is_some());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("dev_config.xml")).unwrap(),
            "<vorlage/>"
        );
        assert_eq!(start(), None, "schon vorhanden");
    }

    #[test]
    fn new_claude_dialog_without_folders_shows_status() {
        let mut app = test_app();
        app.repos.clear();
        app.config.claude_default_dir = None;
        app.open_new_session_dialog(Provider::Claude);
        assert!(app.claude.new_dialog.is_none());
        assert!(app.status_message.is_some());
    }

    fn entry(id: &str) -> SessionEntry {
        SessionEntry {
            session: AiSession {
                rollout: None,
                id: id.into(),
                cwd: "C:\\a".into(),
                title: "t".into(),
                last_prompt: None,
                git_branch: None,
                last_activity: 1,
                work_dirs: Vec::new(),
            },
            repo_path: PathBuf::from("C:\\a"),
            repo_name: "a".to_string(),
            is_worktree: false,
        }
    }

    fn live(id: &str, status: LiveStatus) -> LiveSession {
        LiveSession {
            pid: 1,
            session_id: id.into(),
            cwd: "C:\\a".into(),
            status,
            status_since_ms: 0,
            name: None,
            proc_start: None,
        }
    }

    #[test]
    fn path_change_is_saved_and_survives_an_open_settings_draft() {
        let mut app = test_app();
        app.open_settings();
        app.apply_claude_actions(ClaudeSessionActions {
            full_paths: Some(true),
            ..Default::default()
        });
        assert!(app.config.ai_full_paths && app.config_save_pending);
        assert!(app.settings_state.as_ref().unwrap().draft.ai_full_paths);
    }

    #[test]
    fn claude_view_first_open_starts_scan() {
        let mut app = test_app();
        app.main_view = MainView::ClaudeSessions;
        app.ensure_claude_scan();
        assert!(app.claude.scanning);
        assert!(app.claude.scanned_once);
        assert_eq!(app.claude.scan_generation, 1);
        app.ensure_claude_scan();
        assert_eq!(app.claude.scan_generation, 1);
    }

    #[test]
    fn switching_to_claude_view_starts_scan_once() {
        let mut app = test_app();
        app.set_main_view(MainView::ClaudeSessions);
        assert_eq!(app.main_view, MainView::ClaudeSessions);
        assert_eq!(app.claude.scan_generation, 1);
        app.set_main_view(MainView::Repos);
        app.set_main_view(MainView::ClaudeSessions);
        assert_eq!(app.claude.scan_generation, 1);
    }

    #[test]
    fn claude_result_replaces_sessions() {
        let mut app = test_app();
        app.claude.scanning = true;
        app.apply_claude_result(SessionScan {
            entries: vec![entry("a")],
            ..SessionScan::default()
        });
        assert_eq!(app.claude.scan.entries.len(), 1);
        assert!(!app.claude.scanning);
    }

    #[test]
    fn first_repo_waits_for_session_dirs_before_automatic_scan() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.config.claude_notify = false;
        app.scan_tx.send(ScanResult::Repos(vec![])).unwrap();
        app.poll_scan(&ctx);
        assert!(app.claude.dir_probe.is_none());
        assert_eq!(app.claude.scan_generation, 0);

        let repo = crate::git::RepoInfo::new("/repo".into(), "main".into(), false, false);
        for found in [false, true] {
            app.scan_tx
                .send(ScanResult::Repos(vec![repo.clone()]))
                .unwrap();
            app.poll_scan(&ctx);
            // Antwort des Workers unabhängig vom lokalen Benutzerprofil steuern.
            let (tx, rx) = mpsc::channel();
            assert!(app.claude.dir_probe.replace(rx).is_some());
            app.poll_claude(&ctx);
            assert_eq!(app.claude.scan_generation, 0);
            assert!(!app.live_poll_due(Instant::now()));

            tx.send(found).unwrap();
            app.poll_claude(&ctx);
            assert!(app.claude.dir_probe.is_none());
            assert_eq!(app.claude.scanned_once, found);
            assert_eq!(app.claude.live_inflight, found);
        }
        assert_eq!(app.claude.scan_generation, 1);
        app.scan_tx.send(ScanResult::Repos(vec![])).unwrap();
        app.poll_scan(&ctx);
        assert_eq!(app.claude.scan_generation, 2);
    }

    #[test]
    fn opening_sessions_during_dir_probe_starts_only_one_scan() {
        let mut app = test_app();
        app.repos.push(crate::git::RepoInfo::new(
            "/repo".into(),
            "main".into(),
            false,
            false,
        ));
        let (tx, rx) = mpsc::channel();
        app.claude.dir_probe = Some(rx);
        app.claude_after_scan();
        tx.send(true).unwrap();
        app.set_main_view(MainView::ClaudeSessions);
        assert_eq!(app.claude.scan_generation, 1);
        assert!(app.claude.dir_probe.is_none());
        app.poll_claude(&egui::Context::default());
        assert_eq!(app.claude.scan_generation, 1);
    }

    #[test]
    fn session_count_adds_open_sessions_outside_repos() {
        let mut app = test_app();
        app.apply_claude_result(SessionScan {
            entries: vec![entry("a"), entry("codex:b")],
            ..SessionScan::default()
        });
        app.claude.live = vec![live("a", LiveStatus::Busy), live("x", LiveStatus::Waiting)];
        Arc::get_mut(&mut app.claude.codex).unwrap().live = vec![
            live("codex:b", LiveStatus::Busy),
            live("codex:y", LiveStatus::Idle),
        ];
        assert_eq!(app.claude.session_count(), 4);
        assert_eq!(app.claude.waiting_count(), 1);
    }

    #[test]
    fn week_waits_for_first_live_poll_before_resuming_codex() {
        let mut app = test_app();
        app.claude.scanned_once = true;
        app.apply_claude_result(SessionScan {
            entries: vec![entry("codex:b")],
            ..Default::default()
        });
        assert!(app.claude.session_target("codex:b").is_none());
        // Eine vor dem Scan gestartete Claude-Abfrage kann später eintreffen.
        app.apply_live_poll(LivePoll {
            claude: None,
            includes_codex: false,
            codex: None,
        });
        assert!(app.claude.session_target("codex:b").is_none());
        assert!(app.live_poll_due(Instant::now() + LIVE_POLL_HIDDEN));
        app.apply_live_poll(LivePoll {
            claude: None,
            includes_codex: true,
            codex: Some(Snapshot::default()),
        });
        assert!(matches!(
            app.claude.session_target("codex:b"),
            Some(SessionTarget::Resume(_))
        ));
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn failed_codex_poll_preserves_locks_and_blocks_resume_until_recovery() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("thread-writer-locks");
        let id = "019b1122-aabb-7ccd-8eff-000011112222";
        let key = format!("codex:{id}");
        let mut app = test_app();
        app.apply_claude_result(SessionScan {
            entries: vec![entry(&key), entry("codex:other")],
            ..Default::default()
        });
        let poll = |app: &mut MyApp| {
            app.apply_live_poll(LivePoll {
                claude: Some(vec![]),
                includes_codex: true,
                codex: app.claude.codex.poll(home.path(), &app.claude.targets),
            });
        };
        // Codex legt den Ordner erst mit der ersten Sperre an.
        poll(&mut app);
        assert!(matches!(
            app.claude.session_target(&key),
            Some(SessionTarget::Resume(_))
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join(format!("{id}.lock"));
        let lock = std::fs::File::create(&path).unwrap();
        lock.lock().unwrap();
        poll(&mut app);
        assert!(app.claude.codex.writer_locked(&key));
        assert!(app.claude.session_target("codex:other").is_some());
        drop(lock);
        // Auch bei lesbarem Ordner kann eine einzelne Sperre unprüfbar sein.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        poll(&mut app);
        assert!(app.claude.codex.writer_locked(&key));
        assert!(app.claude.session_target(&key).is_none());
        assert!(app.claude.session_target("codex:other").is_none());
        std::fs::remove_dir_all(&dir).unwrap();
        poll(&mut app);
        assert!(app.claude.codex.writer_locked(&key));
        assert!(app.claude.session_target("codex:other").is_none());
        std::fs::create_dir(&dir).unwrap();
        poll(&mut app);
        assert!(matches!(
            app.claude.session_target(&key),
            Some(SessionTarget::Resume(_))
        ));
    }

    #[test]
    fn week_uses_live_target_or_latest_scan_and_ignores_stale_rows() {
        let mut app = test_app();
        app.claude.codex_checked = true;
        let mut session = entry("codex:b");
        session.session.work_dirs = vec![r"C:\updated".into()];
        app.apply_claude_result(SessionScan {
            entries: vec![entry("a"), session.clone()],
            ..Default::default()
        });
        assert!(
            matches!(app.claude.session_target("codex:b"), Some(SessionTarget::Resume(e)) if e == &session)
        );
        app.claude.live.push(live("a", LiveStatus::Busy));
        Arc::get_mut(&mut app.claude.codex)
            .unwrap()
            .live
            .push(live("codex:b", LiveStatus::Open));
        for id in ["a", "codex:b"] {
            assert!(
                matches!(app.claude.session_target(id), Some(SessionTarget::Open(l)) if l.session_id == id)
            );
        }
        app.claude.live.clear();
        app.apply_claude_result(SessionScan::default());
        assert!(app.claude.session_target("a").is_none());
    }

    #[test]
    fn live_sessions_follow_scan_into_worktree() {
        let mut app = test_app();
        // Gestartet in C:\worktrees, gearbeitet im Worktree C:\worktrees\wt
        let mut e = entry("a");
        e.session.cwd = "C:\\worktrees".into();
        e.repo_path = PathBuf::from("C:\\worktrees\\wt");
        app.apply_claude_result(SessionScan {
            entries: vec![e],
            ..SessionScan::default()
        });
        let mut a = live("a", LiveStatus::Waiting);
        a.cwd = "C:\\worktrees".into();
        app.claude.live = vec![a, live("x", LiveStatus::Busy)];

        let cwds: Vec<String> = app
            .claude
            .live_by_repo()
            .into_iter()
            .map(|l| l.cwd)
            .collect();
        assert_eq!(cwds, ["C:\\worktrees\\wt", "C:\\a"]);
        let wt = std::path::Path::new("C:\\worktrees\\wt");
        assert!(crate::app::repo_badges::claude_running_at(
            &app.claude.live_any_place(),
            wt
        ));
        assert!(crate::app::repo_badges::claude_running_at(
            &app.claude.live_any_place(),
            std::path::Path::new("C:\\worktrees")
        ));
    }

    #[test]
    fn live_poll_interval_depends_on_view() {
        let mut app = test_app();
        let now = Instant::now();
        app.config.claude_notify = false;
        assert!(!app.live_poll_due(now), "vor dem ersten Öffnen nie");
        app.config.claude_notify = true;
        assert!(app.live_poll_due(now), "außer für Benachrichtigungen");
        app.config.claude_notify = false;
        app.claude.scanned_once = true;
        assert!(app.live_poll_due(now));

        app.claude.last_live_poll = Some(now);
        app.main_view = MainView::ClaudeSessions;
        assert!(!app.live_poll_due(now + Duration::from_millis(500)));
        assert!(app.live_poll_due(now + Duration::from_millis(1000)));
        app.main_view = MainView::Repos;
        assert!(!app.live_poll_due(now + Duration::from_millis(1500)));
        assert!(app.live_poll_due(now + Duration::from_secs(2)));

        app.claude.live_inflight = true;
        assert!(!app.live_poll_due(now + Duration::from_secs(60)));
    }

    #[test]
    fn live_change_triggers_throttled_rescan() {
        let mut app = test_app();
        app.claude.scanned_once = true;
        app.claude.live_inflight = true;
        app.apply_live_result(Some(vec![live("a", LiveStatus::Busy)]));
        assert!(!app.claude.live_inflight);
        assert_eq!(app.claude.scan_generation, 1, "neue Session → Scan");

        // gleiche Sessions, nur Status anders → kein Scan
        app.apply_claude_result(SessionScan::default());
        app.claude.last_scan_start = None;
        app.apply_live_result(Some(vec![live("a", LiveStatus::Idle)]));
        assert_eq!(app.claude.scan_generation, 1);

        // Session weg, aber gerade erst gescannt → gedrosselt
        app.claude.last_scan_start = Some(Instant::now());
        app.apply_live_result(Some(vec![]));
        assert_eq!(app.claude.scan_generation, 1);

        // Drosselung vorbei, Sessions unverändert → Scan wird nachgeholt
        app.claude.last_scan_start = Some(Instant::now() - RESCAN_ON_LIVE_CHANGE);
        app.apply_live_result(Some(vec![]));
        assert_eq!(app.claude.scan_generation, 2, "nachgeholt");
        app.apply_claude_result(SessionScan::default());
        app.claude.last_scan_start = None;
        app.apply_live_result(Some(vec![]));
        assert_eq!(app.claude.scan_generation, 2, "nur einmal");
    }

    #[test]
    fn live_change_during_scan_rescans_afterwards() {
        let mut app = test_app();
        app.claude.scanned_once = true;
        app.claude.scanning = true;
        app.apply_live_result(Some(vec![live("a", LiveStatus::Busy)]));
        assert_eq!(app.claude.scan_generation, 0, "Scan läuft noch");
        app.apply_claude_result(SessionScan::default());
        app.apply_live_result(Some(vec![live("a", LiveStatus::Busy)]));
        assert_eq!(app.claude.scan_generation, 1);
    }

    #[test]
    fn codex_retries_a_lock_before_rollout_until_discovered() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("thread-writer-locks");
        std::fs::create_dir(&dir).unwrap();
        let id = "019b1122-aabb-7ccd-8eff-000011112222";
        let lock = std::fs::File::create(dir.join(format!("{id}.lock"))).unwrap();
        lock.lock().unwrap();
        let mut app = test_app();
        app.claude.scanned_once = true;
        let poll = |app: &mut MyApp| {
            let codex = app.claude.codex.poll(home.path(), &app.claude.targets);
            app.apply_live_poll(LivePoll {
                claude: None,
                includes_codex: true,
                codex,
            });
        };
        poll(&mut app);
        assert_eq!(app.claude.scan_generation, 1);
        app.apply_claude_result(SessionScan::default());
        poll(&mut app);
        assert_eq!(app.claude.scan_generation, 1);
        app.claude.last_scan_start = Some(Instant::now() - RESCAN_ON_LIVE_CHANGE);
        poll(&mut app);
        assert_eq!(app.claude.scan_generation, 2);
        app.apply_claude_result(SessionScan::default());
        app.claude.last_scan_start = Some(Instant::now() - RESCAN_ON_LIVE_CHANGE);
        poll(&mut app);
        assert_eq!(
            app.claude.scan_generation, 2,
            "längere Pause nach Fehlversuch"
        );

        let path = home.path().join("rollout.jsonl");
        std::fs::write(
            &path,
            "{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\"}}\n",
        )
        .unwrap();
        let key = format!("codex:{id}");
        let mut found = entry(&key);
        found.session.rollout = Some(path);
        app.claude.last_scan_start = None;
        poll(&mut app);
        assert_eq!(app.claude.scan_generation, 3);
        app.apply_claude_result(SessionScan {
            entries: vec![found],
            ..Default::default()
        });
        assert!(
            app.claude.session_target(&key).is_none(),
            "Die Arbeitswoche darf einen gesperrten Thread vor dem nächsten Poll nicht fortsetzen"
        );
        app.claude.last_scan_start = None;
        poll(&mut app);
        assert_eq!(app.claude.codex.live[0].status, LiveStatus::Busy);
        assert!(matches!(
            app.claude.session_target(&key),
            Some(SessionTarget::Open(_))
        ));
        assert_eq!(
            app.claude.scan_generation, 3,
            "gefunden, kein weiterer Scan"
        );
        // Ein zeitgleich gestarteter Kindprozess kann den Deskriptor bis
        // zum exec mitführen. Vor dem nächsten Poll explizit entsperren.
        lock.unlock().unwrap();
        poll(&mut app);
        assert!(matches!(
            app.claude.session_target(&key),
            Some(SessionTarget::Resume(_))
        ));
    }

    #[test]
    fn codex_stops_retrying_unresolvable_locks_until_they_change() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("thread-writer-locks");
        std::fs::create_dir(&dir).unwrap();
        let hold = |id: &str| {
            let lock = std::fs::File::create(dir.join(format!("{id}.lock"))).unwrap();
            lock.lock().unwrap();
            lock
        };
        let _first = hold("019b1122-aabb-7ccd-8eff-000011112222");
        let mut app = test_app();
        app.claude.scanned_once = true;
        let poll = |app: &mut MyApp| {
            let codex = app.claude.codex.poll(home.path(), &app.claude.targets);
            app.apply_live_poll(LivePoll {
                claude: None,
                includes_codex: true,
                codex,
            });
            app.apply_claude_result(SessionScan::default());
            app.claude.last_scan_start = Some(Instant::now() - CODEX_RETRY_MAX);
        };
        poll(&mut app);
        let mut scans = app.claude.scan_generation;
        for _ in 0..20 {
            poll(&mut app);
        }
        assert!(app.claude.scan_generation > scans, "erst mehrere Versuche");
        scans = app.claude.scan_generation;
        for _ in 0..5 {
            poll(&mut app);
        }
        assert_eq!(app.claude.scan_generation, scans, "dann keine Scans mehr");

        let _second = hold("019b1122-aabb-7ccd-8eff-000011113333");
        poll(&mut app);
        poll(&mut app);
        assert!(
            app.claude.scan_generation > scans,
            "neue Sperre sucht wieder"
        );
    }

    #[test]
    fn codex_live_polling_works_without_claude_and_does_not_notify_as_claude() {
        let mut app = test_app();
        app.claude.scanned_once = true;
        app.config.claude_notify = true;
        let mut snap = Snapshot::default();
        snap.live.push(live("codex:thread", LiveStatus::Busy));
        app.apply_live_poll(LivePoll {
            claude: None,
            includes_codex: true,
            codex: Some(snap),
        });
        let mut snap = Snapshot::default();
        snap.live.push(live("codex:thread", LiveStatus::Waiting));
        app.apply_live_poll(LivePoll {
            claude: None,
            includes_codex: true,
            codex: Some(snap),
        });
        assert!(app.live_poll_due(Instant::now() + Duration::from_secs(2)));
        assert_eq!(app.claude.waiting_count(), 1);
        assert!(app.claude.outbox.is_empty());
        let in_use: Vec<_> = app
            .claude
            .live_by_repo()
            .into_iter()
            .map(|l| l.session_id)
            .collect();
        assert_eq!(in_use, ["codex:thread"]);
        assert!(crate::app::repo_badges::claude_running_at(
            &app.claude.live_any_place(),
            std::path::Path::new("C:/a")
        ));
        let badges =
            crate::app::repo_badges::session_badges(app.claude.live_sessions(), &app.claude.scan);
        assert_eq!(
            badges[&crate::claude_sessions::path_key("C:/a")]
                .codex
                .unwrap()
                .status,
            LiveStatus::Waiting
        );
    }

    #[test]
    fn missing_sessions_dir_pauses_polling() {
        let mut app = test_app();
        app.config.claude_notify = true;
        let now = Instant::now();
        assert!(app.live_poll_due(now));
        app.claude.live_inflight = true;
        app.apply_live_result(None);
        assert!(app.claude.live.is_empty());
        assert!(!app.live_poll_due(now + Duration::from_secs(5)));
        assert!(app.live_poll_due(now + LIVE_DIR_MISSING_BACKOFF + Duration::from_secs(1)));
        app.apply_live_result(Some(vec![]));
        assert!(app.live_poll_due(Instant::now() + Duration::from_secs(2)));
    }

    #[test]
    fn check_preview_reads_only_changed_files() {
        let dir = std::env::temp_dir().join(format!("gm-preview-{}", std::process::id()));
        let proj = dir.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let file = proj.join("s1.jsonl");
        std::fs::write(&file, "").unwrap();

        let missing = check_preview("nope".into(), find_session_file(&dir, "nope"), None, false);
        assert_eq!(missing.file, None);
        assert_eq!(missing.items.as_ref().map(Vec::len), Some(0));

        let first = check_preview("s1".into(), find_session_file(&dir, "s1"), None, false);
        assert_eq!(first.file.as_deref(), Some(file.as_path()));
        assert!(first.items.is_some(), "erstes Lesen");
        let again = check_preview("s1".into(), first.file.clone(), first.stamp, true);
        assert!(again.items.is_none(), "unverändert → nicht neu lesen");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn git_probe_refreshes_clean_dirty_and_clean_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        git2::Repository::init(path).unwrap();
        let ctx = egui::Context::default();
        let mut probe = GitProbe::default();
        let start = Instant::now();
        let mut settle = |now| {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let result = probe.poll(path, now, &ctx);
                if probe.pending.is_none() {
                    return result;
                }
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        assert_eq!(settle(start), Some(false));
        let file = path.join("change.txt");
        std::fs::write(&file, "change").unwrap();
        assert_eq!(settle(start), Some(false), "Stand bleibt kurz im Cache");
        assert_eq!(settle(start + Duration::from_secs(3)), Some(true));
        std::fs::remove_file(file).unwrap();
        assert_eq!(settle(start + Duration::from_secs(6)), Some(false));
    }

    fn wait_for_preview(app: &mut MyApp, key: &str, now: Instant) -> Vec<String> {
        let ctx = egui::Context::default();
        let start = Instant::now();
        loop {
            app.refresh_previews(now, &ctx);
            if app.claude.preview_meta[key].inflight.is_none() {
                return app.claude.previews[key]
                    .iter()
                    .map(|p| p.text.clone())
                    .collect();
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn claude_preview_switches_copies_immediately_after_scan() {
        use std::{fs, time::SystemTime};
        let home = tempfile::tempdir().unwrap();
        let repos = [crate::git::RepoInfo::new(
            home.path().to_owned(),
            "main".into(),
            false,
            false,
        )];
        let mut app = test_app();
        app.claude.expanded.insert("same".into());
        let now = Instant::now();
        let mut cache = SessionCache::default();
        for name in ["b", "a"] {
            let dir = home.path().join(name);
            fs::create_dir(&dir).unwrap();
            let path = dir.join("same.jsonl");
            let msg =
                serde_json::json!({"type":"user","cwd":home.path(),"message":{"content":name}});
            fs::write(&path, msg.to_string()).unwrap();
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(SystemTime::UNIX_EPOCH)
                .unwrap();
            app.apply_claude_result(scan_sessions(home.path(), &repos, &mut cache));
            assert_eq!(wait_for_preview(&mut app, "same", now), [name]);
        }
    }

    #[test]
    fn codex_revert_keeps_only_the_referenced_history_in_cards_search_and_preview() {
        use crate::claude_sessions::session_matches_search;
        use serde_json::json;
        use std::fs;
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("sessions");
        let repo = home.path().join("repo");
        fs::create_dir(&dir).unwrap();
        fs::create_dir(&repo).unwrap();
        let repos = [crate::git::RepoInfo::new(
            repo.clone(),
            "main".into(),
            false,
            false,
        )];
        let id = "019b1122-aabb-7ccd-8eff-000011112222";
        let second = "019b1122-aabb-7ccd-8eff-000011112223";
        let third = "019b1122-aabb-7ccd-8eff-000011112224";
        let key = format!("codex:{id}");
        let name = format!("rollout-2026-12-17T10-00-00-{id}");
        let meta = |base: serde_json::Value| {
            json!({"type":"session_meta","payload":{
                "id":id, "cwd":repo, "history_base":base
            }})
        };
        let prompt =
            |s: &str| json!({"type":"event_msg","payload":{"type":"user_message","message":s}});
        let original = format!("{}\n{}\n", meta(json!(null)), prompt("Anfang ü"));
        let discarded = format!(
            "{}\n{}\n",
            json!({"type":"turn_context","payload":{"cwd":home.path()}}),
            prompt("Gelöscht")
        );
        fs::write(
            dir.join(format!("{name}.jsonl.zst")),
            zstd::encode_all(format!("{original}{discarded}").as_bytes(), 1).unwrap(),
        )
        .unwrap();
        let middle = format!(
            "{}\n{}\n",
            meta(json!({"thread_id":id,
            "end_byte_offset":original.len(), "end_ordinal_exclusive":2})),
            prompt("Zweite Frage")
        );
        fs::write(
            dir.join(format!("{name}_{second}.jsonl")),
            format!("{middle}{discarded}"),
        )
        .unwrap();
        let path = dir.join(format!("{name}_{third}.jsonl"));
        let current = meta(json!({"thread_id":second,
            "end_byte_offset":middle.len(), "end_ordinal_exclusive":4}));
        fs::write(&path, format!("{current}\n")).unwrap();

        let mut cache = CodexCache::default();
        let mut scan = || {
            let mut s = SessionScan::default();
            codex_sessions::merge(home.path(), &repos, &mut cache, &mut s);
            assert_eq!(s.entries.len(), 1);
            let e = &s.entries[0];
            assert_eq!(e.session.rollout.as_ref(), Some(&path));
            assert!(!session_matches_search(e, "Gelöscht"));
            s
        };
        let found = scan();
        assert_eq!(found.entries[0].session.title, "Anfang ü");
        assert!(session_matches_search(&found.entries[0], "Zweite Frage"));
        fs::write(
            home.path().join("session_index.jsonl"),
            json!({"id":id,"thread_name":"Umbenannt"}).to_string(),
        )
        .unwrap();
        let named = scan();
        assert_eq!(named.entries[0].session.title, "Umbenannt");
        assert_eq!(
            named.entries[0].session.last_prompt.as_deref(),
            Some("Zweite Frage")
        );

        let mut app = test_app();
        app.claude.expanded.insert(key.clone());
        let mut now = Instant::now();
        let mut preview = |scan: SessionScan| {
            app.apply_claude_result(scan);
            now += PREVIEW_CHECK;
            wait_for_preview(&mut app, &key, now)
        };
        assert_eq!(preview(named), ["Anfang ü", "Zweite Frage"]);
        fs::write(&path, format!("{current}\n{}\n", prompt("Neu"))).unwrap();
        let updated = scan();
        assert_eq!(
            updated.entries[0].session.last_prompt.as_deref(),
            Some("Neu")
        );
        assert_eq!(preview(updated), ["Anfang ü", "Zweite Frage", "Neu"]);
    }

    #[test]
    fn codex_preview_reloads_on_growth_with_unchanged_mtime() {
        use std::io::Write;
        let mut file = tempfile::NamedTempFile::new().unwrap();
        let id = "codex:thread".to_string();
        let first = check_preview(id.clone(), Some(file.path().to_owned()), None, false);
        writeln!(file, "{}", serde_json::json!({"type":"event_msg","payload":{"type":"agent_message","message":"New"}})).unwrap();
        file.as_file().set_modified(first.stamp.unwrap().0).unwrap();
        let next = check_preview(id, first.file, first.stamp, true);
        assert_eq!(first.stamp.unwrap().0, next.stamp.unwrap().0);
        assert_eq!(next.items.unwrap()[0].text, "New");
    }

    #[test]
    fn ai_sessions_do_not_resume_codex_while_its_lock_is_unresolved() {
        let mut app = test_app();
        let resume = |app: &mut MyApp, id: &str| {
            app.status_message = None;
            app.config.repo_usage.clear();
            app.apply_claude_actions(ClaudeSessionActions {
                resume: Some(entry(id)),
                ..Default::default()
            });
            !app.config.repo_usage.is_empty()
        };
        assert!(!resume(&mut app, "codex:b"));
        assert_eq!(
            app.status_message,
            Some(tr(app.config.language, "codex_resume_blocked"))
        );
        assert!(resume(&mut app, "claude-session"));
        app.claude.codex_checked = true;
        assert!(resume(&mut app, "codex:b"));
    }

    #[test]
    fn codex_resume_records_the_assigned_worktree_once() {
        let mut app = test_app();
        app.claude.codex_checked = true;
        let mut session = entry("codex:019b1122-aabb-7ccd-8eff-000011112222");
        session.repo_path = PathBuf::from("worktree");
        session.is_worktree = true;
        let key = crate::config::AppConfig::repo_state_key(&session.repo_path);
        let start = crate::config::AppConfig::repo_state_key(Path::new(&session.session.cwd));
        app.apply_claude_actions(ClaudeSessionActions {
            resume: Some(session),
            ..Default::default()
        });
        let usage = &app.config.repo_usage[&key];
        assert_eq!(usage.open_count, 1);
        assert!(usage.last_opened.is_some());
        assert!(!app.config.repo_usage.contains_key(&start));
        assert!(app.config_save_pending);
    }

    #[test]
    fn codex_focus_failure_is_delivered_by_worker() {
        let mut app = test_app();
        app.config.claude_notify = false;
        app.apply_claude_actions(ClaudeSessionActions {
            focus_codex: Some("codex:invalid".into()),
            ..Default::default()
        });
        assert!(app.status_message.is_none());
        assert!(app.claude.focus_rx.is_some());
        let start = Instant::now();
        while app.claude.focus_rx.is_some() {
            assert!(start.elapsed() < Duration::from_secs(5));
            app.poll_claude(&egui::Context::default());
            std::thread::yield_now();
        }
        assert_eq!(
            app.status_message,
            Some(tr(app.config.language, "claude_focus_failed"))
        );
    }

    #[test]
    fn busy_to_waiting_queues_notice_unless_disabled() {
        let mut app = test_app();
        app.config.language = crate::i18n::Language::De;
        app.claude.live = vec![live("a", LiveStatus::Busy)];
        app.apply_live_result(Some(vec![live("a", LiveStatus::Waiting)]));
        assert_eq!(app.claude.outbox.len(), 1);
        let toast = &app.claude.outbox[0].toast;
        assert_eq!(toast.status, "Claude wartet auf dich");
        assert_eq!(toast.header, "AI Sessions");
        assert!(toast.attribution.starts_with("wartet auf dich · "));
        assert!(toast.attribution.contains('a'), "Ort im Text");
        assert_eq!(toast.kind, NotifyKind::Waiting);
        assert_eq!(toast.button_terminal, "Terminal öffnen");
        assert_eq!(app.claude.outbox[0].pid, 1);
        assert_eq!(app.claude.outbox[0].session_id, "a");
        assert_eq!(
            app.claude.scan_generation, 0,
            "ohne geöffnete Ansicht kein Scan"
        );

        app.claude.outbox.clear();
        app.main_view = MainView::ClaudeSessions;
        app.claude.live = vec![live("a", LiveStatus::Busy)];
        app.apply_live_result(Some(vec![live("a", LiveStatus::Idle)]));
        assert_eq!(app.claude.outbox.len(), 1, "auch bei offener Ansicht");
        app.claude.outbox.clear();

        app.config.claude_notify = false;
        app.claude.live = vec![live("a", LiveStatus::Busy)];
        app.apply_live_result(Some(vec![live("a", LiveStatus::Idle)]));
        assert!(app.claude.outbox.is_empty(), "abgeschaltet");
    }

    #[test]
    fn toggle_preview_expands_and_collapses() {
        let mut app = test_app();
        let toggle = |app: &mut MyApp| {
            app.apply_claude_actions(ClaudeSessionActions {
                toggle_preview: Some("s1".into()),
                ..ClaudeSessionActions::default()
            })
        };
        toggle(&mut app);
        assert!(app.claude.expanded.contains("s1"));
        app.claude.previews.insert("s1".into(), Vec::new());
        toggle(&mut app);
        assert!(app.claude.expanded.is_empty());
        app.refresh_previews(Instant::now(), &egui::Context::default());
        assert!(app.claude.previews.is_empty(), "zugeklappt → verworfen");
    }

    #[test]
    fn failed_focus_shows_status_message() {
        let mut app = test_app();
        app.apply_claude_actions(ClaudeSessionActions {
            focus: Some(u32::MAX),
            ..ClaudeSessionActions::default()
        });
        assert_eq!(
            app.status_message.as_deref(),
            Some(tr(app.config.language, "claude_focus_failed").as_str())
        );
    }
}
