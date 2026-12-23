//! Lokale Skripte. Der Auftrag gehört der App und überlebt einen Ansichtswechsel.
use super::{MainView, MyApp};
use crate::i18n::{tr, tr_fmt};
use crate::scripts::runner::{self, Event};
use crate::scripts::{Deck, Invocation, Status};
use crate::ui::scripts::{self, Action, ViewState};
use egui::{Context, RichText};
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

const OUTPUT_LIMIT: usize = 64 * 1024;

fn append_tail(buffer: &mut String, text: &str) {
    buffer.push_str(text);
    if buffer.len() > OUTPUT_LIMIT {
        // Platz für weitere Zeilen lassen, damit nicht jedes Mal der ganze
        // Puffer verschoben werden muss. Nie mitten im UTF-8-Zeichen trennen.
        let mut cut = buffer.len() - OUTPUT_LIMIT * 3 / 4;
        while !buffer.is_char_boundary(cut) {
            cut += 1
        }
        buffer.replace_range(..cut, "…\n");
    }
}

#[derive(Default)]
struct PendingOutput {
    text: String,
    progress: Option<u8>,
}

struct Job {
    id: u64,
    target: Option<u64>,
    start: Instant,
    output: Arc<Mutex<PendingOutput>>,
    result: mpsc::Receiver<Result<i32, String>>,
}

#[derive(Default, PartialEq, Eq)]
enum Exit {
    #[default]
    Stay,
    Ask,
    AfterRun,
}

#[derive(Default)]
pub(super) struct Scripts {
    pub(super) deck: Deck,
    view: ViewState,
    pending: Option<Invocation>,
    job: Option<Job>,
    notice: Option<u64>,
    exit: Exit,
}

impl Scripts {
    fn spawn(
        &mut self,
        snapshot: Invocation,
        ctx: &Context,
        execute: impl FnOnce(&Invocation, &mut dyn FnMut(Event)) -> Result<i32, String> + Send + 'static,
    ) -> Result<(), String> {
        let (tx, result) = mpsc::channel();
        let id = snapshot.script.id;
        let target = snapshot.script.follow.as_ref().map(|f| f.card);
        let output = Arc::new(Mutex::new(PendingOutput::default()));
        let writer = Arc::clone(&output);
        let ctx = ctx.clone();
        self.deck.begin(&snapshot);
        let start = Instant::now();
        let thread = std::thread::Builder::new()
            .name("script".into())
            .spawn(move || {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    execute(&snapshot, &mut |event| {
                        let mut batch = writer.lock().unwrap_or_else(|e| e.into_inner());
                        match event {
                            Event::Output(line) => append_tail(&mut batch.text, &line),
                            Event::Progress(percent) => batch.progress = Some(percent),
                        }
                    })
                }));
                if let Ok(result) = outcome {
                    let _ = tx.send(result);
                }
                ctx.request_repaint();
            });
        self.notice = Some(id);
        if let Err(e) = thread {
            self.deck.finish(id, false, false);
            self.deck.last.get_mut(&id).unwrap().output = e.to_string();
            return Err(e.to_string());
        }
        self.job = Some(Job {
            id,
            target,
            start,
            output,
            result,
        });
        Ok(())
    }
}

impl MyApp {
    pub(super) fn poll_scripts(&mut self, ctx: &Context) {
        let Some(job) = self.scripts.job.as_ref() else {
            return;
        };
        let lang = self.config.language;
        let id = job.id;
        let result = job.result.try_recv();
        let run = self.scripts.deck.last.get_mut(&id).expect("active script");
        run.duration = job.start.elapsed();
        // Gebündelte Ausgabe statt einer unbegrenzten Queue je Zeile, auch
        // wenn das Hauptfenster im Tray liegt. Erst nach try_recv leeren.
        let batch = std::mem::take(&mut *job.output.lock().unwrap_or_else(|e| e.into_inner()));
        append_tail(&mut run.output, &batch.text);
        if batch.progress.is_some() {
            run.progress = batch.progress;
        }
        let failure = match result {
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => Some(tr(lang, "script_crash")),
            Ok(Ok(0)) => None,
            Ok(Ok(code)) => Some(tr_fmt(lang, "script_exit_code", &[&code.to_string()])),
            Ok(Err(message)) => Some(message),
        };
        if let Some(message) = &failure {
            append_tail(&mut run.output, message);
        }
        let linked = job.target.is_some();
        #[cfg(windows)]
        if failure.is_some() && self.updates.cancel_for_script_error() {
            // Während des Updates aufgelaufene Quit-Aktionen abfangen,
            // solange das Skript noch als aktiv gilt.
            self.poll_tray_service_actions(ctx);
            self.set_status(tr(lang, "script_update_cancelled"));
            self.scripts.exit = Exit::Ask;
        }
        self.scripts.deck.finish(id, failure.is_none(), linked);
        self.scripts.job = None;
        let exit = std::mem::take(&mut self.scripts.exit);
        if exit == Exit::AfterRun && failure.is_none() {
            self.should_quit = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if exit != Exit::Stay && failure.is_some() {
            self.reveal_script(id);
            self.show_main_window(ctx);
        }
        ctx.request_repaint();
    }

    pub(super) fn defer_script_quit(&mut self, ctx: &Context) -> bool {
        if self.scripts.deck.active.is_none() {
            return false;
        }
        self.scripts.exit = Exit::Ask;
        self.show_main_window(ctx);
        true
    }

    fn reveal_script(&mut self, id: u64) {
        self.set_main_view(MainView::Scripts);
        self.scripts.deck.focus = Some(id);
        if self.scripts.deck.active.is_none() {
            self.scripts.notice = None
        }
    }

    pub(super) fn show_script_status(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(id) = self.scripts.notice else {
            return false;
        };
        let Some(run) = self.scripts.deck.last.get(&id) else {
            return false;
        };
        let Some(card) = self.config.scripts.iter().find(|c| c.id == id) else {
            return false;
        };
        let lang = self.config.language;
        let state = match run.state {
            Status::Running => "sc_running",
            Status::Success => "sc_success",
            Status::Failed => "sc_failed",
        };
        let elapsed = crate::ui::claude_anim::format_elapsed(run.duration.as_millis() as i64);
        let mut label = format!(
            "{} · {} · {}",
            crate::text::snippet(&card.name, 40),
            tr(lang, state),
            elapsed
        );
        if run.state == Status::Running {
            ui.add(egui::Spinner::new().size(13.));
            if let Some(percent) = run.progress {
                label.push_str(&format!(" · {percent} %"))
            }
        }
        if self.scripts.exit == Exit::AfterRun {
            label.push_str(" · ");
            label.push_str(&tr(lang, "script_quit_waiting"));
        }
        let finished = run.state != Status::Running;
        let mut caption = RichText::new(label).size(12.);
        if run.state == Status::Failed {
            caption = caption.color(ui.visuals().error_fg_color)
        }
        if ui.link(caption).clicked() {
            self.reveal_script(id)
        }
        if finished && ui.small_button(tr(lang, "close")).clicked() {
            self.scripts.notice = None
        }
        true
    }

    pub(super) fn show_scripts(&mut self, ui: &mut egui::Ui) {
        let state = &mut self.scripts;
        if let Some(action) = scripts::show(
            ui,
            self.config.language,
            &self.config.scripts,
            &mut state.view,
            &mut state.deck,
        ) {
            if let Err(e) = self.script_action(action) {
                self.error = Some(e)
            }
            ui.ctx().request_repaint();
        }
    }

    fn launch_script(&mut self, invocation: Invocation) -> Result<(), String> {
        let lang = self.config.language;
        if self.should_quit || self.updates.installing() || self.scripts.deck.active.is_some() {
            return Err(tr(lang, "script_busy"));
        }
        self.scripts
            .spawn(invocation, &self.ctx, move |request, emit| {
                let args = request
                    .script
                    .params
                    .iter()
                    .zip(&request.values)
                    .map(|(p, v)| (p.name.clone(), v.clone()))
                    .collect::<Vec<_>>();
                runner::run(Path::new(&request.script.path), &args, lang, emit)
            })
    }

    fn script_action(&mut self, action: Action) -> Result<(), String> {
        let lang = self.config.language;
        let cards = &mut self.config.scripts;
        let deck = &mut self.scripts.deck;
        match action {
            Action::Start(id) => {
                let snapshot = deck.snapshot(cards, id, lang)?;
                if snapshot.script.confirm {
                    self.scripts.pending = Some(snapshot);
                    return Ok(());
                }
                return self.launch_script(snapshot);
            }
            Action::Follow(id) => return deck.follow(cards, id, lang),
            Action::Save(_) | Action::Remove(_) if deck.active.is_some() => {
                return Err(tr(lang, "script_busy"));
            }
            Action::Save(mut script) => {
                script.validate(cards, lang)?;
                if script.id == 0 {
                    script.id = (1..).find(|id| cards.iter().all(|c| c.id != *id)).unwrap();
                    deck.focus = Some(script.id);
                    cards.push(script);
                } else {
                    let idx = cards
                        .iter()
                        .position(|c| c.id == script.id)
                        .ok_or_else(|| tr(lang, "script_invalid_card"))?;
                    deck.invalidate(cards, script.id);
                    deck.focus = Some(script.id);
                    cards[idx] = script;
                }
            }
            Action::Remove(id) => {
                deck.invalidate(cards, id);
                cards.retain(|c| c.id != id);
                for card in cards {
                    if card.follow.as_ref().is_some_and(|f| f.card == id) {
                        card.follow = None
                    }
                }
                deck.last.remove(&id);
                if self.scripts.notice == Some(id) {
                    self.scripts.notice = None
                }
                if deck.focus == Some(id) {
                    deck.focus = None
                }
            }
        }
        self.sync_settings_draft(|draft, cfg| draft.scripts.clone_from(&cfg.scripts));
        self.save_config();
        Ok(())
    }

    pub(super) fn show_script_dialogs(&mut self, ctx: &Context) {
        let lang = self.config.language;
        if self.scripts.exit == Exit::Ask {
            let mut wait = false;
            let mut keep = false;
            let modal = egui::Modal::new(egui::Id::unique("script_exit")).show(ctx, |ui| {
                ui.set_width(425.);
                ui.heading(tr(lang, "script_quit"));
                if let Some(script) = self
                    .config
                    .scripts
                    .iter()
                    .find(|s| Some(s.id) == self.scripts.deck.active)
                {
                    ui.label(tr_fmt(lang, "script_quit_hint", &[&script.name]));
                }
                ui.separator();
                ui.horizontal(|ui| {
                    keep = ui.button(tr(lang, "script_keep")).clicked();
                    wait = ui.button(tr(lang, "script_quit_after")).clicked();
                });
            });
            if wait {
                self.scripts.exit = Exit::AfterRun
            } else if keep || modal.should_close() {
                self.scripts.exit = Exit::Stay
            }
            return;
        }
        let Some(snapshot) = &self.scripts.pending else {
            return;
        };
        let mut confirm = false;
        let mut cancel = false;
        let script = &snapshot.script;
        let modal = egui::Modal::new(egui::Id::unique("script_confirm")).show(ctx, |ui| {
            ui.set_width(485.);
            ui.heading(tr_fmt(lang, "script_confirm", &[&script.name]));
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(ctx.content_rect().height() * 0.55)
                .show(ui, |ui| {
                    ui.colored_label(ui.visuals().warn_fg_color, &script.warning);
                    ui.add_space(6.);
                    ui.label(RichText::new(&script.path).monospace().small());
                    ui.add_space(6.);
                    for (p, value) in script.params.iter().zip(&snapshot.values) {
                        ui.label(format!("{} (-{})  ·  {}", p.label, p.name, value));
                    }
                });
            ui.separator();
            ui.horizontal(|ui| {
                cancel = ui.button(tr(lang, "cancel")).clicked();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    confirm = ui
                        .button(
                            RichText::new(tr(lang, "script_run_now"))
                                .strong()
                                .color(ui.visuals().error_fg_color),
                        )
                        .clicked();
                });
            });
        });
        if confirm {
            let invocation = self.scripts.pending.take().unwrap();
            if let Err(e) = self.launch_script(invocation) {
                self.error = Some(e)
            }
            ctx.request_repaint();
        } else if cancel || modal.should_close() {
            self.scripts.pending = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::test_app;
    use crate::scripts::{Follow, Parameter, Script};

    fn card() -> Script {
        Script {
            name: "Report".into(),
            path: std::env::temp_dir()
                .join("Demo Script.ps1")
                .display()
                .to_string(),
            params: vec![Parameter {
                name: "Format".into(),
                label: "Format".into(),
                default: "PDF".into(),
                ..Default::default()
            }],
            confirm: true,
            warning: "Overwrite report".into(),
            ..Default::default()
        }
    }

    #[test]
    fn local_edits_survive_an_open_settings_draft_and_removal_unlinks() {
        let mut app = test_app();
        app.open_settings();
        app.script_action(Action::Save(card())).unwrap();
        let id = app.config.scripts[0].id;
        assert_ne!(id, 0);
        let next = Script {
            name: "Next".into(),
            follow: Some(Follow {
                card: id,
                from: "Format".into(),
                to: "Format".into(),
            }),
            ..card()
        };
        app.script_action(Action::Save(next)).unwrap();
        let second = app.config.scripts[1].id;
        assert_ne!(second, id);
        app.script_action(Action::Remove(id)).unwrap();
        assert_eq!(app.config.scripts.len(), 1);
        assert_eq!(app.config.scripts[0].id, second);
        assert!(app.config.scripts[0].follow.is_none());
        assert_eq!(
            app.settings_state.as_ref().unwrap().draft.scripts,
            app.config.scripts
        );
        assert!(app.config_save_pending);
    }

    #[test]
    fn confirmation_freezes_arguments_and_worker_finishes_in_other_view() {
        let mut app = test_app();
        let ctx = egui::Context::default();
        app.script_action(Action::Save(card())).unwrap();
        let card = app.config.scripts[0].clone();
        app.scripts.deck.values_mut(&card)[0] = "CSV".into();
        app.script_action(Action::Start(card.id)).unwrap();
        assert!(app.scripts.deck.active.is_none());
        let selected = app.scripts.pending.take().unwrap();
        app.scripts.deck.values_mut(&card)[0] = "PDF".into();
        app.scripts
            .spawn(selected, &ctx, |request, send| {
                assert_eq!(request.values, ["CSV"]);
                send(Event::Progress(45));
                send(Event::Output("done\n".into()));
                Ok(0)
            })
            .unwrap();
        assert!(app.script_action(Action::Start(card.id)).is_err());
        assert!(app.script_action(Action::Remove(card.id)).is_err());
        app.main_view = MainView::Repos;
        settle(&mut app, &ctx);
        let run = &app.scripts.deck.last[&card.id];
        assert_eq!(run.output, "done\n");
        assert_eq!(run.state, Status::Success);
        assert_eq!(run.progress, Some(45));
        assert_eq!(run.values[0].1, "CSV");
        assert_eq!(app.main_view, MainView::Repos);
        app.reveal_script(card.id);
        assert_eq!(app.main_view, MainView::Scripts);
        assert_eq!(app.scripts.deck.focus, Some(card.id));
    }

    fn settle(app: &mut MyApp, ctx: &egui::Context) {
        let start = Instant::now();
        while app.scripts.deck.active.is_some() {
            app.poll_scripts(ctx);
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[cfg(windows)]
    #[test]
    fn failed_script_cancels_waiting_update_and_queued_tray_quit() {
        let mut app = test_app();
        let ctx = egui::Context::default();
        app.script_action(Action::Save(card())).unwrap();
        let id = app.config.scripts[0].id;
        app.script_action(Action::Start(id)).unwrap();
        let selected = app.scripts.pending.take().unwrap();
        app.scripts.spawn(selected, &ctx, |_, _| Ok(3)).unwrap();
        let (go, wait) = mpsc::channel();
        app.updates.wait_for_restart_in_test(go);
        let (tx, rx) = mpsc::channel();
        app.tray_action_rx = Some(rx);
        tx.send(crate::tray_service::TrayAction::Quit).unwrap();
        app.window_visible = false;

        settle(&mut app, &ctx);
        assert_eq!(wait.try_recv(), Err(mpsc::TryRecvError::Disconnected));
        assert!(!app.updates.installing());
        app.poll_tray_service_actions(&ctx);
        assert!(!app.should_quit);
        assert!(app.window_visible);
        assert_eq!(app.main_view, MainView::Scripts);
        assert_eq!(app.scripts.deck.focus, Some(id));
        assert_eq!(app.scripts.deck.last[&id].state, Status::Failed);
        assert_eq!(
            app.status_message,
            Some(tr(app.config.language, "script_update_cancelled"))
        );
    }

    #[test]
    fn deferred_quit_waits_and_only_closes_after_success() {
        for code in [0, 3] {
            let mut app = test_app();
            let ctx = egui::Context::default();
            app.script_action(Action::Save(card())).unwrap();
            let id = app.config.scripts[0].id;
            app.script_action(Action::Start(id)).unwrap();
            let selected = app.scripts.pending.take().unwrap();
            app.scripts
                .spawn(selected, &ctx, move |_, send| {
                    send(Event::Output("ü".repeat(90_000)));
                    send(Event::Output("end\n".into()));
                    Ok(code)
                })
                .unwrap();
            app.window_visible = false;
            assert!(app.defer_script_quit(&ctx));
            assert!(!app.should_quit);
            assert!(app.window_visible);
            app.scripts.exit = Exit::AfterRun;
            app.window_visible = false;
            settle(&mut app, &ctx);
            assert_eq!(app.should_quit, code == 0);
            let run = &app.scripts.deck.last[&id];
            assert!(run.output.len() <= OUTPUT_LIMIT);
            assert!(run.output.contains("end\n"));
            if code != 0 {
                assert!(app.window_visible);
                assert_eq!(run.state, Status::Failed);
                assert!(run.output.contains('3'));
                assert_eq!(app.main_view, MainView::Scripts);
            }
        }
    }
}
