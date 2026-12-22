//! Das Journal liest ganze Verläufe erst bei geöffneter Arbeitswoche.
//! Es blockiert weder den Live-Poll noch den normalen Session-Scan.
use super::MyApp;
use crate::i18n::{tr, Language};
use crate::ui::work_week::View;
use crate::work_week::{sources, Cache, Journal};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

const REFRESH: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct WeekState {
    view: Option<View>,
    cache: Cache,
    pending: Option<Receiver<(Cache, Journal)>>,
    pattern: String,
    updated: Option<Instant>,
    dirty: bool,
}

impl WeekState {
    pub(super) fn invalidate(&mut self) {
        self.dirty = true;
    }

    pub(super) fn status(&self, lang: Language) -> String {
        self.view
            .as_ref()
            .map_or_else(|| tr(lang, "week_loading"), |v| v.status(lang))
    }

    fn poll(&mut self) {
        let Some(rx) = &self.pending else { return };
        match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => self.dirty = true,
            Ok((cache, journal)) => {
                self.cache = cache;
                self.updated = Some(Instant::now());
                if let Some(view) = &mut self.view {
                    view.update(journal);
                } else {
                    self.view = Some(View::new(journal));
                }
            }
        }
        self.pending = None;
    }
}

impl MyApp {
    pub(super) fn show_work_week(&mut self, ui: &mut egui::Ui) {
        let week = &mut self.work_week;
        week.poll();
        let due = week.updated.is_none_or(|t| t.elapsed() >= REFRESH);
        let pattern = &self.config.work_week_ticket_regex;
        if week.pending.is_none()
            && !self.claude.scanning
            && (due || week.dirty || week.pattern != *pattern)
        {
            let sources = sources(&self.claude.scan);
            let mut cache = std::mem::take(&mut week.cache);
            let (tx, rx) = mpsc::channel();
            week.pending = Some(rx);
            week.dirty = false;
            week.pattern.clone_from(pattern);
            let pattern = pattern.clone();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let journal = cache.build(sources, &pattern);
                let _ = tx.send((cache, journal));
                ctx.request_repaint();
            });
        }
        let lang = self.config.language;
        if let Some(view) = &mut week.view {
            let actions = view.show(
                ui,
                &self.config,
                week.pending.is_some() || self.claude.scanning,
                |id| self.claude.session_target(id),
            );
            self.apply_claude_actions(actions);
        } else {
            ui.vertical_centered(|ui| {
                ui.add_space(60.0);
                ui.spinner();
                ui.weak(tr(lang, "week_loading"));
            });
        }
        ui.ctx().request_repaint_after(REFRESH);
    }
}
