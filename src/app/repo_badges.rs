//! Offene Merge Requests den Repo-Karten zuordnen (Chip auf der Karte) und
//! Sprung von dort in die MR-Ansicht.

use std::collections::HashMap;
use std::path::PathBuf;

use super::{MainView, MyApp};
use crate::claude_live::{LiveSession, LiveStatus};
use crate::claude_sessions::{path_key, Provider, SessionScan};
use crate::gitlab::badge::MrBadge;
use crate::ui::merge_requests::MrFocus;
use crate::ui::repo_list::RepoSessions;

/// Ein Badge je Ordner; Priorität: eigene vor fremden, dann neuestes
/// `updated_at`. Bei Gleichstand gewinnt der erste Treffer.
pub(crate) fn pick_badges(hits: Vec<(PathBuf, MrBadge)>) -> HashMap<PathBuf, MrBadge> {
    let rank = |b: &MrBadge| (b.mine, b.updated_at);
    let mut out: HashMap<PathBuf, MrBadge> = HashMap::new();
    for (path, badge) in hits {
        match out.get(&path) {
            Some(old) if rank(old) >= rank(&badge) => {}
            _ => {
                out.insert(path, badge);
            }
        }
    }
    out
}

/// Je Ordner und Anbieter die wichtigste Session für Anzeige und Klick.
/// Rückfragen haben Vorrang, danach Arbeit, Bereitschaft und unbekannter Status.
pub(crate) fn session_badges<'a>(
    live: impl Iterator<Item = &'a LiveSession>,
    scan: &SessionScan,
) -> HashMap<String, RepoSessions<'a>> {
    let mut out = HashMap::<String, RepoSessions>::new();
    let rank = |s: &LiveSession| (s.status.rank(), s.status == LiveStatus::Open);
    for session in live {
        let key = path_key(&session.repo_dir(scan).to_string_lossy());
        let badges = out.entry(key).or_default();
        let slot = match Provider::from_key(&session.session_id) {
            Provider::Claude => &mut badges.claude,
            Provider::Codex => &mut badges.codex,
        };
        if slot.is_none_or(|old| rank(session) < rank(old)) {
            *slot = Some(session);
        }
    }
    out
}

/// Läuft (egal in welchem Zustand) eine Claude Session in diesem Ordner?
pub(crate) fn claude_running_at(live: &[LiveSession], path: &std::path::Path) -> bool {
    let key = path_key(&path.to_string_lossy());
    live.iter().any(|s| path_key(&s.cwd) == key)
}

impl MyApp {
    /// Karte je Repo-Ordner neu: offene MRs, deren Quell-Branch dort laut
    /// Scan ausgecheckt ist. Nach jedem Abruf und Umsortieren von `repos`.
    pub(super) fn update_repo_mrs(&mut self) {
        let Some(snap) = self.mr_snapshot.as_deref() else {
            self.repo_mrs.clear();
            return;
        };
        let cfg = &self.config.merge_requests;
        let uninvolved = snap.uninvolved.iter().flat_map(|u| u.mrs.iter());
        let tagged = snap
            .mine
            .iter()
            .map(|m| (m, true))
            .chain(snap.others.iter().map(|m| (m, false)))
            .chain(uninvolved.map(|m| (m, false)));
        let hits = tagged
            .filter_map(|(mr, mine)| {
                let path = self.mr_checked_out_at(mr)?;
                Some((path, MrBadge::with_cfg(mr, mine, cfg)))
            })
            .collect();
        self.repo_mrs = pick_badges(hits);
    }

    /// Chip der Repo-Karte: in die MR-Ansicht wechseln und die Zeile
    /// hervorheben.
    pub(super) fn focus_mr(&mut self, host_key: &str, id: &str) {
        self.main_view = MainView::MergeRequests;
        // Ein offener MR steht nicht unter „Gemergt“
        self.mr_view.mine_merged = false;
        // Eine aktive Suche könnte die Zeile ausblenden: Fokus ginge verloren
        self.mr_view.mine_query.clear();
        self.mr_view.others_query.clear();
        self.mr_view.focus = Some(MrFocus::new(host_key, id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::test_app;
    use crate::git::RepoInfo;
    use crate::gitlab::model::{MergeRequest, MrSnapshot, UninvolvedList};
    use crate::gitlab::remote::GlabHost;
    use crate::gitlab::remote::RemoteInfo;

    const HOST: &str = "gitlab.example.com";

    fn badge(id: &str, mine: bool, updated_at: Option<i64>) -> MrBadge {
        let mr = MergeRequest {
            id: id.to_string(),
            updated_at,
            ..MergeRequest::default()
        };
        MrBadge::from_mr(&mr, mine)
    }

    #[test]
    fn pick_badges_prefers_mine_then_newest() {
        let dir = PathBuf::from("/r/a");
        let picked = pick_badges(vec![
            (dir.clone(), badge("old-other", false, Some(1))),
            (dir.clone(), badge("new-other", false, Some(9))),
            (dir.clone(), badge("old-mine", true, Some(2))),
            (dir.clone(), badge("new-mine", true, Some(5))),
            (PathBuf::from("/r/b"), badge("b", false, None)),
        ]);
        assert_eq!(picked.len(), 2);
        assert_eq!(picked[&dir].id, "new-mine");
        assert_eq!(picked[&PathBuf::from("/r/b")].id, "b");
        // ohne eigene gewinnt der neueste fremde
        let picked = pick_badges(vec![
            (dir.clone(), badge("old", false, Some(1))),
            (dir.clone(), badge("new", false, Some(9))),
        ]);
        assert_eq!(picked[&dir].id, "new");
    }

    fn app_with_repo() -> MyApp {
        let mut app = test_app();
        app.glab_hosts = vec![GlabHost {
            key: HOST.to_string(),
            user: "taltmann".to_string(),
            ..GlabHost::default()
        }];
        let mut repo = RepoInfo::new(
            PathBuf::from("/tmp/gm-badge-test/app"),
            "feature/x".to_string(),
            false,
            false,
        );
        repo.remotes = vec![RemoteInfo::new(
            "origin",
            "git@gitlab.example.com:group/app.git",
        )];
        app.repos = vec![repo];
        app.update_mr_hosts();
        app
    }

    fn mr(n: u64, branch: &str) -> MergeRequest {
        MergeRequest {
            host_key: HOST.to_string(),
            id: format!("gid://gitlab/MergeRequest/{n}"),
            iid: n,
            source_branch: branch.to_string(),
            source_project_path: Some("group/app".to_string()),
            project_path: "group/app".to_string(),
            ..MergeRequest::default()
        }
    }

    #[test]
    fn update_repo_mrs_maps_checked_out_branch() {
        let mut app = app_with_repo();
        app.update_repo_mrs();
        assert!(app.repo_mrs.is_empty(), "ohne Snapshot leer");

        app.mr_snapshot = Some(Box::new(MrSnapshot {
            mine: vec![mr(1, "feature/x")],
            others: vec![mr(2, "other")],
            uninvolved: Some(UninvolvedList {
                mrs: vec![mr(3, "feature/y")],
                ..UninvolvedList::default()
            }),
            ..MrSnapshot::default()
        }));
        app.update_repo_mrs();
        let path = PathBuf::from("/tmp/gm-badge-test/app");
        assert_eq!(app.repo_mrs.len(), 1);
        assert_eq!(app.repo_mrs[&path].iid, 1);
        assert!(app.repo_mrs[&path].mine);

        app.mr_snapshot = None;
        app.update_repo_mrs();
        assert!(app.repo_mrs.is_empty());
    }

    #[test]
    fn focus_mr_switches_view_and_sets_focus() {
        let mut app = test_app();
        assert_eq!(app.main_view, MainView::Repos);
        app.focus_mr(HOST, "gid://x/1");
        assert_eq!(app.main_view, MainView::MergeRequests);
        let focus = app.mr_view.focus.as_ref().expect("focus");
        assert_eq!(
            (focus.host_key.as_str(), focus.id.as_str()),
            (HOST, "gid://x/1")
        );
        assert!(!focus.scrolled);
    }

    #[test]
    fn focus_mr_leaves_merged_toggle() {
        let mut app = test_app();
        app.mr_view.mine_merged = true;
        app.focus_mr(HOST, "gid://x/1");
        assert!(!app.mr_view.mine_merged);
    }

    #[test]
    fn focus_mr_clears_mr_search() {
        let mut app = test_app();
        app.mr_view.mine_query = "shop".into();
        app.mr_view.others_query = "fix".into();
        app.focus_mr(HOST, "gid://x/1");
        assert!(app.mr_view.mine_query.is_empty());
        assert!(app.mr_view.others_query.is_empty());
    }

    #[test]
    fn more_page_updates_repo_mrs() {
        use crate::app::merge_requests::MrResult;
        use crate::gitlab::service::UninvolvedPage;
        let mut app = app_with_repo();
        app.mr_snapshot = Some(Box::new(MrSnapshot {
            uninvolved: Some(UninvolvedList::default()),
            ..MrSnapshot::default()
        }));
        app.mr_more_pending = 1;
        app.mr_tx
            .send(MrResult::MorePage {
                epoch: 0,
                host_key: HOST.to_string(),
                page: Ok(UninvolvedPage {
                    host_key: HOST.to_string(),
                    mrs: vec![mr(7, "feature/x")],
                    ..UninvolvedPage::default()
                }),
            })
            .expect("send");
        app.poll_mr(&egui::Context::default());
        let path = PathBuf::from("/tmp/gm-badge-test/app");
        assert_eq!(app.repo_mrs[&path].iid, 7);
    }

    fn render(app: &mut MyApp, ctx: &egui::Context) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            ..egui::RawInput::default()
        };
        let output = ctx.run_ui(raw, |ui| app.show_mr_view(ui));
        output.drop_without_applying_deltas();
    }

    fn app_with_mr_snapshot() -> MyApp {
        let mut app = app_with_repo();
        app.mr_snapshot = Some(Box::new(MrSnapshot {
            mine: vec![mr(1, "feature/x")],
            per_host: vec![crate::gitlab::model::HostStatus {
                host_key: HOST.to_string(),
                user: Some("taltmann".to_string()),
                ..Default::default()
            }],
            ..MrSnapshot::default()
        }));
        app
    }

    /// Aus dem Tray: zwischen Klick und erstem Zeichnen kann Zeit vergehen
    #[test]
    fn focus_highlight_starts_when_first_drawn() {
        let mut app = app_with_mr_snapshot();
        let ctx = egui::Context::default();
        app.focus_mr(HOST, "gid://gitlab/MergeRequest/1");
        let past = std::time::Instant::now() - crate::app::mr_checkout::HIGHLIGHT_DURATION;
        app.mr_view.focus.as_mut().expect("focus").since = past;
        render(&mut app, &ctx);
        let focus = app.mr_view.focus.as_ref().expect("noch hervorgehoben");
        assert!(focus.since > past);
    }

    #[test]
    fn focus_survives_frames_then_expires() {
        let mut app = app_with_mr_snapshot();
        let ctx = egui::Context::default();
        app.focus_mr(HOST, "gid://gitlab/MergeRequest/1");
        render(&mut app, &ctx);
        // Zeile gefunden und angescrollt, Fokus bleibt
        assert!(app.mr_view.focus.as_ref().is_some_and(|f| f.scrolled));
        render(&mut app, &ctx);
        assert!(app.mr_view.focus.is_some());
        // abgelaufen
        let past = std::time::Instant::now()
            - crate::app::mr_checkout::HIGHLIGHT_DURATION
            - std::time::Duration::from_millis(10);
        app.mr_view.focus.as_mut().expect("focus").since = past;
        render(&mut app, &ctx);
        assert_eq!(app.mr_view.focus, None);
    }

    #[test]
    fn focus_dropped_when_row_not_drawn() {
        let mut app = app_with_mr_snapshot();
        let ctx = egui::Context::default();
        app.focus_mr(HOST, "gid://gitlab/MergeRequest/99");
        render(&mut app, &ctx);
        assert_eq!(app.mr_view.focus, None);
    }

    fn live(pid: u32, cwd: &str, status: LiveStatus) -> LiveSession {
        LiveSession {
            pid,
            session_id: format!("s{pid}"),
            cwd: cwd.to_string(),
            status,
            status_since_ms: 0,
            name: None,
            proc_start: None,
        }
    }

    #[test]
    fn badges_pick_one_session_per_provider_and_keep_the_focus_target() {
        let mut sessions = [
            live(1, "/code/app", LiveStatus::Busy),
            live(2, "/code/app", LiveStatus::Waiting),
            live(3, "/code/web", LiveStatus::Shell),
            live(4, "/code/web", LiveStatus::Idle),
            live(5, "/code/idle", LiveStatus::Idle),
            live(0, "/code/app/", LiveStatus::Idle),
            live(0, "/code/app", LiveStatus::Open),
            live(0, "/code/web", LiveStatus::Busy),
            live(0, "/code/web", LiveStatus::Waiting),
        ];
        for (i, session) in sessions[5..].iter_mut().enumerate() {
            session.session_id = format!("codex:{i}");
        }
        let map = session_badges(sessions.iter(), &SessionScan::default());
        assert_eq!(map.len(), 3);
        assert_eq!(map["/code/app"].claude.unwrap().pid, 2);
        assert_eq!(map["/code/app"].codex.unwrap().session_id, "codex:0");
        assert_eq!(map["/code/web"].claude.unwrap().pid, 3);
        assert_eq!(map["/code/web"].codex.unwrap().session_id, "codex:3");
        assert_eq!(map["/code/idle"].claude.unwrap().pid, 5);
        assert!(map["/code/idle"].codex.is_none());
    }
}
