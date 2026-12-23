use super::MyApp;
use crate::i18n::{tr, tr_fmt};
use crate::ui::settings::UpdateCheck;
use crate::updater::{check_for_update_result, UpdateInfo};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

#[derive(Default)]
pub(super) struct Updates {
    check: Option<Receiver<Result<Option<UpdateInfo>, String>>>,
    current: bool,
    error: Option<String>,
    info: Option<UpdateInfo>,
    #[cfg(windows)]
    stage: Stage,
    #[cfg(windows)]
    worker: Option<Receiver<Download>>,
}

#[cfg(windows)]
#[derive(Default)]
enum Stage {
    #[default]
    Idle,
    Downloading(u64),
    Waiting(mpsc::Sender<()>),
    Preparing,
    Failed(String),
}

#[cfg(windows)]
enum Download {
    Progress(u64),
    Verified(mpsc::Sender<()>),
    Finished(Result<(), String>),
}

impl Updates {
    #[cfg(all(test, windows))]
    pub(super) fn wait_for_restart_in_test(&mut self, go: mpsc::Sender<()>) {
        self.stage = Stage::Waiting(go);
    }

    // Ein fehlgeschlagenes Skript darf seine einzige Diagnose nicht durch
    // einen bereits angeforderten Neustart verlieren.
    #[cfg(windows)]
    pub(super) fn cancel_for_script_error(&mut self) -> bool {
        if matches!(self.stage, Stage::Downloading(_) | Stage::Waiting(_)) {
            self.dismiss();
            return true;
        }
        false
    }

    fn dismiss(&mut self) {
        self.info = None;
        #[cfg(windows)]
        {
            self.worker = None;
            self.stage = Stage::Idle;
        }
    }

    pub(super) fn settings(&self) -> UpdateCheck<'_> {
        UpdateCheck {
            checking: self.check.is_some(),
            current: self.current,
            error: self.error.as_deref(),
            requested: false,
        }
    }

    pub(super) fn installing(&self) -> bool {
        #[cfg(windows)]
        return matches!(self.stage, Stage::Waiting(_) | Stage::Preparing);
        #[cfg(not(windows))]
        false
    }
}

impl MyApp {
    pub(super) fn check_updates(&mut self, startup: bool) {
        if self.updates.check.is_some() || self.updates.info.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.updates.check = Some(rx);
        self.updates.error = None;
        self.updates.current = false;
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            if startup {
                std::thread::sleep(Duration::from_secs(2));
            }
            let outcome =
                std::panic::catch_unwind(|| check_for_update_result(env!("CARGO_PKG_VERSION")))
                    .unwrap_or_else(|_| Err("GitHub API".into()));
            let _ = tx.send(outcome);
            ctx.request_repaint();
        });
    }

    pub(super) fn poll_updates(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.updates.check {
            let result = match rx.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err("GitHub API".into()),
            };
            self.updates.check = None;
            self.updates.current = matches!(result, Ok(None));
            self.updates.error = None;
            match result {
                Ok(info) => {
                    self.updates.info = info;
                }
                Err(e) => {
                    self.set_status(tr_fmt(self.config.language, "tray_update_error", &[&e]));
                    self.updates.error = Some(e);
                }
            }
            ctx.request_repaint();
        }
        #[cfg(windows)]
        self.poll_install(ctx);
    }

    #[cfg(windows)]
    fn download_update(&mut self, asset: crate::updater::Asset) {
        let lang = self.config.language;
        let (tx, rx) = mpsc::channel();
        self.updates.stage = Stage::Downloading(0);
        self.updates.worker = Some(rx);
        self.ctx.request_repaint();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            // The worker owns all temporary files. Closing the dialog drops
            // both channels, so even a last-moment cancel prevents handoff.
            let result = crate::updater::install::download(&asset, lang, |n| {
                tx.send(Download::Progress(n)).is_ok()
            })
            .and_then(|dir| {
                let (go, wait) = mpsc::channel();
                let _ = tx.send(Download::Verified(go));
                ctx.request_repaint();
                if wait.recv().is_err() {
                    return Err(tr(lang, "update_interrupted"));
                }
                crate::updater::install::prepare(dir, &asset, lang)
                    .map_err(|e| tr_fmt(lang, "update_prepare_error", &[&e.to_string()]))
            });
            let _ = tx.send(Download::Finished(result));
            ctx.request_repaint();
        });
    }

    #[cfg(any(windows, test))]
    fn can_restart_for_update(&self) -> bool {
        !self.git_busy.holds_refs()
            && !self.auto_fetching
            && self.branch_switch.is_none()
            && self.pending_branch_switches.is_empty()
            && !self.projects.has_jobs()
            && self.scripts.deck.active.is_none()
    }

    #[cfg(windows)]
    fn poll_install(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.updates.worker else {
            return;
        };
        loop {
            let result = match rx.try_recv() {
                Ok(Download::Progress(n)) => {
                    self.updates.stage = Stage::Downloading(n);
                    continue;
                }
                Ok(Download::Verified(go)) => {
                    self.updates.stage = Stage::Waiting(go);
                    break;
                }
                Ok(Download::Finished(result)) => result,
                Err(TryRecvError::Disconnected) => {
                    Err(tr(self.config.language, "update_interrupted"))
                }
                Err(TryRecvError::Empty) => break,
            };
            self.updates.worker = None;
            match result {
                Ok(()) => {
                    self.should_quit = true;
                    self.save_config_now();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Err(e) => self.updates.stage = Stage::Failed(e),
            }
            return;
        }
        if let Stage::Waiting(go) = &self.updates.stage {
            if self.can_restart_for_update() {
                let _ = go.send(());
                self.updates.stage = Stage::Preparing;
            }
        }
        ctx.request_repaint_after(Duration::from_millis(100));
    }

    pub(super) fn show_update_dialog(&mut self, ctx: &egui::Context) {
        let Some(info) = &self.updates.info else {
            return;
        };
        let lang = self.config.language;
        let mut close = false;
        let mut start = false;
        let asset = info
            .asset
            .as_ref()
            .filter(|_| cfg!(all(windows, target_arch = "x86_64")));
        let response = egui::Modal::new(egui::Id::unique("update_dialog")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.heading(tr(lang, "update_available_title"));
            ui.label(format!(
                "{} → {}",
                crate::updater::normalize_version(&info.current_version),
                crate::updater::normalize_version(&info.latest_version)
            ));
            ui.add_space(8.0);
            #[cfg(windows)]
            match &self.updates.stage {
                Stage::Downloading(bytes) => {
                    let total = asset.unwrap().size;
                    ui.label(tr(lang, "update_downloading"));
                    ui.add(egui::ProgressBar::new(*bytes as f32 / total as f32).show_percentage());
                    ui.label(format!(
                        "{:.1} / {:.1} MB",
                        *bytes as f64 / 1e6,
                        total as f64 / 1e6
                    ));
                    close = ui.button(tr(lang, "cancel")).clicked();
                    return;
                }
                Stage::Waiting(_) | Stage::Preparing => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(tr(
                            lang,
                            if matches!(self.updates.stage, Stage::Waiting(_)) {
                                "update_waiting"
                            } else {
                                "update_installing"
                            },
                        ));
                    });
                    if matches!(self.updates.stage, Stage::Waiting(_)) {
                        close = ui.button(tr(lang, "cancel")).clicked();
                    }
                    return;
                }
                Stage::Failed(e) => {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
                Stage::Idle => {}
            }
            if let Some(body) = info.body.as_deref().filter(|body| !body.trim().is_empty()) {
                egui::ScrollArea::vertical()
                    .max_height(160.0)
                    .show(ui, |ui| {
                        ui.label(body);
                    });
            }
            ui.add_space(8.0);
            if asset.is_some() {
                ui.label(tr(lang, "update_restart"));
                if self.show_settings {
                    ui.label(tr(lang, "update_settings_warning"));
                }
            } else if cfg!(windows) {
                ui.label(tr(lang, "update_manual_only"));
            }
            ui.horizontal_wrapped(|ui| {
                if asset.is_some() {
                    start = ui.button(tr(lang, "update_now")).clicked();
                }
                close = ui.button(tr(lang, "update_later")).clicked();
                ui.hyperlink_to(tr(lang, "update_manual"), &info.url);
            });
        });
        #[cfg(windows)]
        if matches!(self.updates.stage, Stage::Preparing) {
            return;
        }
        if close || response.should_close() {
            self.updates.dismiss();
        } else if start {
            #[cfg(windows)]
            self.download_update(asset.unwrap().clone());
        }
    }
}

#[cfg(test)]
mod update_tests {
    use super::*;
    use crate::app::tests;
    #[test]
    fn checking_manually_reports_latest_or_error_and_permits_retry() {
        let mut app = tests::test_app();
        for outcome in [Ok(None), Err("offline".to_owned())] {
            let (tx, rx) = mpsc::channel();
            app.updates.check = Some(rx);
            tx.send(outcome.clone()).unwrap();
            app.poll_updates(&egui::Context::default());
            assert!(app.updates.check.is_none());
            assert_eq!(app.updates.current, outcome.is_ok());
            assert_eq!(app.updates.error, outcome.err());
            assert!(app.updates.info.is_none());
        }
    }

    #[cfg(windows)]
    #[test]
    fn verified_download_can_be_cancelled_while_git_is_busy() {
        let mut app = tests::test_app();
        app.auto_fetching = true;
        let (tx, rx) = mpsc::channel();
        app.updates.worker = Some(rx);
        let (go, wait) = mpsc::channel();
        tx.send(Download::Verified(go)).unwrap();
        app.poll_install(&egui::Context::default());
        assert_eq!(wait.try_recv(), Err(TryRecvError::Empty));
        app.updates.dismiss();
        assert_eq!(wait.try_recv(), Err(TryRecvError::Disconnected));
        assert!(!app.updates.installing());
        assert!(!app.should_quit);
    }

    #[test]
    fn update_dialog_opens_for_available_release() {
        let mut app = tests::test_app();
        let (tx, rx) = mpsc::channel();
        app.updates.check = Some(rx);
        tx.send(Ok(Some(crate::updater::UpdateInfo {
            current_version: "0.1.1".into(),
            latest_version: "v1.0.0".into(),
            url: "https://github.com/TimAltmann/gitmanager/releases".into(),
            body: None,
            asset: None,
        })))
        .unwrap();
        app.poll_updates(&egui::Context::default());
        assert!(app.updates.info.is_some());
        assert!(!app.updates.current);
        assert!(app.updates.error.is_none());
    }

    #[test]
    #[cfg(windows)]
    fn script_failure_cancels_the_waiting_handoff() {
        let mut updates = Updates::default();
        let (go, wait) = mpsc::channel();
        updates.stage = Stage::Waiting(go);
        assert!(updates.cancel_for_script_error());
        assert!(matches!(wait.try_recv(), Err(TryRecvError::Disconnected)));
        assert!(!updates.installing());
    }

    #[test]
    fn restart_waits_for_running_script() {
        let mut app = tests::test_app();
        app.scripts.deck.active = Some(1);
        assert!(!app.can_restart_for_update());
        app.scripts.deck.active = None;
        assert!(app.can_restart_for_update());
    }

    #[test]
    fn restart_waits_for_git_operations() {
        use crate::app::GitBusy;
        let mut app = tests::test_app();
        assert!(app.can_restart_for_update());
        app.git_busy = GitBusy::Cleanup;
        assert!(!app.can_restart_for_update());
        app.git_busy = GitBusy::Idle;
        app.auto_fetching = true;
        assert!(!app.can_restart_for_update());
        app.auto_fetching = false;
        app.pending_branch_switches
            .push(("repo".into(), "main".into()));
        assert!(!app.can_restart_for_update());
        app.branch_switch = app.pending_branch_switches.pop();
        assert!(!app.can_restart_for_update());
        app.branch_switch = None;
        assert!(app.can_restart_for_update());
    }
}
