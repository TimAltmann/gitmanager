//! Lokale Skripte. Karten und Editor teilen die Ansicht, nicht die Eingabewerte.
mod editor;

use crate::i18n::{tr, tr_fmt, Language};
use crate::scripts::{Deck, ParamKind, Run, Script, Status};
use crate::ui::claude_anim::format_elapsed;
use crate::ui::icons::mr;
use crate::ui::widgets::{culled, icon_button, icon_image};
use editor::{EditAction, Editor};
use egui::{
    vec2, Align, Button, Color32, Frame, Label, Layout, Margin, RichText, ScrollArea, Stroke, Ui,
};
use std::time::Duration;

#[derive(Default)]
pub struct ViewState {
    editor: Option<Editor>,
    paused: bool,
    expanded: Option<u64>,
    highlight: Option<(u64, f64)>,
}

pub enum Action {
    Start(u64),
    Save(Script),
    Remove(u64),
    Follow(u64),
}

fn accent(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(125, 193, 255)
    } else {
        Color32::from_rgb(16, 96, 188)
    }
}

fn primary(ui: &Ui, label: &str) -> Button<'static> {
    let (fg, bg) = if ui.visuals().dark_mode {
        (Color32::from_rgb(10, 32, 54), accent(ui))
    } else {
        (Color32::WHITE, accent(ui))
    };
    Button::new(RichText::new(label).color(fg).strong())
        .min_size(vec2(90.0, 32.0))
        .corner_radius(6)
        .fill(bg)
        .stroke(Stroke::NONE)
}

pub fn show(
    ui: &mut Ui,
    lang: Language,
    cards: &[Script],
    state: &mut ViewState,
    data: &mut Deck,
) -> Option<Action> {
    let now = ui.input(|i| i.time);
    let focus = data.focus.take();
    if let Some(id) = focus {
        // Ein Sprung aus der Statusleiste darf keinen Entwurf verwerfen.
        state.paused = state.editor.is_some();
        state.expanded = data.last.contains_key(&id).then_some(id);
        state.highlight = Some((id, now + 3.0));
        ui.ctx().request_repaint_after(Duration::from_secs(3));
    }
    if !state.paused {
        if let Some(editor) = &mut state.editor {
            let result = editor.show(ui, lang, cards)?;
            state.editor = None;
            return match result {
                EditAction::Save(card) => Some(Action::Save(card)),
                EditAction::Remove(id) => Some(Action::Remove(id)),
                EditAction::Cancel => None,
            };
        }
    }
    ui.horizontal_wrapped(|ui| {
        ui.set_row_height(30.0);
        ui.strong(tr(lang, "sc_title"));
        ui.weak(cards.len().to_string());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let button = if state.paused {
                Button::new(tr(lang, "sc_resume"))
            } else {
                Button::new((RichText::new("+").size(16.0), tr(lang, "se_new")))
            };
            let button = button.min_size(vec2(0.0, 30.0));
            if ui.add_enabled(data.active.is_none(), button).clicked() {
                if !state.paused {
                    state.editor = Some(Editor::new(Script::default()));
                }
                state.paused = false;
            }
        });
    });
    ui.add_space(8.0);
    if cards.is_empty() {
        ui.vertical_centered(|ui| {
            ui.add_space(32.0);
            ui.add(icon_image(mr::ICON_TERMINAL, 38.0, accent(ui)));
            ui.add_space(8.0);
            ui.set_max_width(ui.available_width().min(360.0));
            ui.label(tr(lang, "sc_empty"));
        });
        return None;
    }

    let mut action = None;
    ScrollArea::vertical()
        .id_salt("script_cards")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
            let count = if ui.available_width() >= 700.0 { 2 } else { 1 };
            for row in cards.chunks(count) {
                let id = ui.make_persistent_id(("scripts", row[0].id, row.len()));
                let scroll = row.iter().any(|c| focus == Some(c.id));
                culled(ui, id, scroll, |ui| {
                    ui.columns(count, |columns| {
                        // Erst alle Felder abmessen, dann die Startzeile in beiden
                        // Karten auf gleicher Höhe anordnen.
                        let mut frames = Vec::with_capacity(row.len());
                        let mut height = 0.0_f32;
                        for (ui, card) in columns.iter_mut().zip(row) {
                            let running = data.active == Some(card.id);
                            let highlight = state
                                .highlight
                                .is_some_and(|(id, until)| id == card.id && until > now);
                            let highlighted = running || highlight;
                            let mut frame = Frame::new()
                                .fill(ui.visuals().window_fill)
                                .stroke(if highlighted {
                                    Stroke::new(2.0, accent(ui))
                                } else {
                                    ui.visuals().widgets.noninteractive.bg_stroke
                                })
                                .corner_radius(9)
                                .inner_margin(if highlighted { 13 } else { 14 })
                                .begin(ui);
                            frame.content_ui.push_id(("script", card.id), |ui| {
                                header(
                                    ui,
                                    lang,
                                    card,
                                    state,
                                    data.last.get(&card.id),
                                    data.active.is_some(),
                                );
                                ui.add_enabled_ui(!running, |ui| {
                                    fields(ui, card, data.values_mut(card));
                                });
                                if card.confirm {
                                    warning(ui, &card.warning);
                                }
                            });
                            height = height.max(frame.content_ui.min_size().y);
                            frames.push(frame);
                        }
                        for ((ui, card), mut frame) in columns.iter_mut().zip(row).zip(frames) {
                            let body = &mut frame.content_ui;
                            body.add_space(height - body.min_size().y);
                            body.push_id(("script_footer", card.id), |ui| {
                                if let Some(next) = footer(ui, lang, card, cards, state, data) {
                                    action = Some(next);
                                }
                            });
                            let response = frame.end(ui);
                            if focus == Some(card.id) {
                                response.scroll_to_me(Some(Align::Min));
                            }
                        }
                    });
                });
            }
        });
    action
}

fn header(
    ui: &mut Ui,
    lang: Language,
    card: &Script,
    state: &mut ViewState,
    run: Option<&Run>,
    busy: bool,
) {
    let accent = accent(ui);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        Frame::new()
            .fill(accent.gamma_multiply(0.13))
            .corner_radius(7)
            .inner_margin(7)
            .show(ui, |ui| {
                ui.add(icon_image(mr::ICON_TERMINAL, 18.0, accent));
            });
        let compact = ui.available_width() < 290.0;
        ui.vertical(|ui| {
            let edit_width = if compact { 36.0 } else { 96.0 };
            ui.set_width((ui.available_width() - edit_width).max(64.0));
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add(Label::new(RichText::new(&card.name).size(15.0).strong()).truncate())
                .on_hover_text(format!("{}\n{}", card.name, card.path));
            if let Some(run) = run {
                let expanded = state.expanded == Some(card.id);
                if status_button(ui, lang, run, expanded) {
                    state.expanded = (!expanded).then_some(card.id);
                }
            } else {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr(lang, "sc_never")).size(12.0));
                });
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            let edit = tr(lang, "sc_edit");
            let enabled = !busy && state.editor.is_none();
            let clicked = if compact {
                icon_button(ui, mr::ICON_CODE, &edit, false, enabled).clicked()
            } else {
                let icon = icon_image(mr::ICON_CODE, 14.0, ui.visuals().text_color());
                ui.add_enabled(
                    enabled,
                    Button::new((icon, edit)).frame_when_inactive(false),
                )
                .clicked()
            };
            if clicked {
                state.editor = Some(Editor::new(card.clone()));
            }
        });
    });
}

fn status_button(ui: &mut Ui, lang: Language, run: &Run, expanded: bool) -> bool {
    let (key, icon, color) = match run.state {
        Status::Running => ("sc_running", mr::ICON_CIRCLE_NOTCH, accent(ui)),
        Status::Success => (
            "sc_success",
            mr::ICON_CHECK_CIRCLE,
            if ui.visuals().dark_mode {
                Color32::from_rgb(103, 216, 162)
            } else {
                Color32::from_rgb(12, 118, 79)
            },
        ),
        Status::Failed => ("sc_failed", mr::ICON_X_CIRCLE, ui.visuals().error_fg_color),
    };
    let time = if run.state == Status::Running {
        format_elapsed(run.duration.as_millis() as i64)
    } else {
        run.started.format("%H:%M").to_string()
    };
    let text = RichText::new(format!("{} · {time}", tr(lang, key)))
        .size(12.0)
        .color(color);
    let arrow = egui::Atom::paint(vec2(12.0, 12.0), move |ui, args| {
        let c = args.rect.center();
        let y = if expanded { -2.0 } else { 2.0 };
        ui.painter().add(egui::Shape::line(
            vec![c + vec2(-4.0, -y), c + vec2(0.0, y), c + vec2(4.0, -y)],
            Stroke::new(1.0, color),
        ));
    });
    let button = Button::new((icon_image(icon, 14.0, color), text, arrow))
        .gap(4.0)
        .frame_when_inactive(false)
        .truncate();
    ui.add(button)
        .on_hover_text(tr(lang, "sc_details"))
        .clicked()
}

fn fields(ui: &mut Ui, card: &Script, values: &mut [String]) {
    let count = if ui.available_width() >= 310.0 { 2 } else { 1 };
    for (params, values) in card.params.chunks(count).zip(values.chunks_mut(count)) {
        ui.columns(params.len(), |columns| {
            for ((ui, p), value) in columns.iter_mut().zip(params).zip(values) {
                ui.spacing_mut().item_spacing.y = 5.0;
                let label = ui
                    .add(Label::new(RichText::new(&p.label).strong()).truncate())
                    .on_hover_text(format!("{}  ·  -{}", p.label, p.name));
                let size = vec2(ui.available_width(), 32.0);
                ui.spacing_mut().interact_size.y = size.y;
                let visuals = ui.visuals_mut();
                visuals.widgets.inactive.bg_stroke = visuals.widgets.noninteractive.bg_stroke;
                visuals.widgets.inactive.weak_bg_fill = visuals.extreme_bg_color;
                match p.kind {
                    ParamKind::Text => {
                        let input = egui::TextEdit::singleline(value)
                            .id_salt(&p.name)
                            .align(egui::Align2::LEFT_CENTER)
                            .margin(Margin::symmetric(8, 6));
                        ui.add_sized(size, input).labelled_by(label.id);
                    }
                    ParamKind::Choice => {
                        egui::ComboBox::from_id_salt(&p.name)
                            .width(size.x)
                            .selected_text(value.clone())
                            .truncate()
                            .show_ui(ui, |ui| {
                                ui.set_max_width(size.x);
                                for choice in &p.choices {
                                    if ui.selectable_label(value == choice, choice).clicked() {
                                        value.clone_from(choice);
                                    }
                                }
                            })
                            .response
                            .labelled_by(label.id)
                            .on_hover_text(value.as_str());
                    }
                    ParamKind::Fixed => {
                        Frame::new()
                            .fill(ui.visuals().widgets.inactive.bg_fill)
                            .corner_radius(6)
                            .inner_margin(Margin::symmetric(8, 0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.add(icon_image(
                                        mr::ICON_LOCK,
                                        14.0,
                                        ui.visuals().text_color(),
                                    ));
                                    ui.add(Label::new(value.as_str()).truncate())
                                        .on_hover_text(value.as_str());
                                });
                            });
                    }
                }
            }
        });
    }
}

fn warning(ui: &mut Ui, text: &str) {
    let fg = if ui.visuals().dark_mode {
        Color32::from_rgb(255, 202, 110)
    } else {
        Color32::from_rgb(141, 70, 5)
    };
    Frame::new()
        .fill(Color32::from_rgba_unmultiplied(245, 160, 24, 35))
        .corner_radius(6)
        .inner_margin(8)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.add(icon_image(mr::ICON_WARNING, 15.0, fg));
                ui.add(Label::new(RichText::new(text).size(12.0).color(fg)).wrap());
            });
        });
}

fn footer(
    ui: &mut Ui,
    lang: Language,
    card: &Script,
    cards: &[Script],
    state: &ViewState,
    data: &mut Deck,
) -> Option<Action> {
    let running = data.active == Some(card.id);
    let mut action = None;
    ui.horizontal(|ui| {
        let reset = Button::new((
            icon_image(mr::ICON_ARROW_U, 14.0, ui.visuals().text_color()),
            tr(lang, "sc_defaults"),
        ))
        .min_size(vec2(0.0, 32.0))
        .frame_when_inactive(false);
        if ui.add_enabled(!running, reset).clicked() {
            data.inputs.remove(&card.id);
        }
        let invalid = card.validate_values(data.values_mut(card), lang).err();
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let key = if running {
                "sc_running"
            } else if card.confirm {
                "sc_confirm"
            } else {
                "sc_start"
            };
            let tint = if ui.visuals().dark_mode {
                Color32::BLACK
            } else {
                Color32::WHITE
            };
            let start =
                primary(ui, &tr(lang, key)).left_text(icon_image(mr::ICON_PLAY_CIRCLE, 15.0, tint));
            let enabled = data.active.is_none() && !state.paused && invalid.is_none();
            let response = ui.add_enabled(enabled, start);
            if response.clicked() {
                action = Some(Action::Start(card.id));
            }
            if let Some(message) = invalid {
                response.on_disabled_hover_text(message);
            } else if state.paused {
                response.on_disabled_hover_text(tr(lang, "sc_resume"));
            } else if !running && data.active.is_some() {
                response.on_disabled_hover_text(tr(lang, "script_busy"));
            }
        });
    });
    if let Some(run) = data.last.get(&card.id) {
        if run.state == Status::Running {
            if let Some(percent) = run.progress {
                ui.scope(|ui| {
                    ui.visuals_mut().extreme_bg_color = ui.visuals().widgets.inactive.bg_fill;
                    ui.add(
                        egui::ProgressBar::new(f32::from(percent) / 100.0)
                            .text(format!("{percent}%"))
                            .desired_width(ui.available_width()),
                    );
                });
            }
        }
        if run.state == Status::Success && run.can_follow {
            if let Some(target) = card
                .follow
                .as_ref()
                .and_then(|f| cards.iter().find(|c| c.id == f.card))
            {
                let label = tr_fmt(lang, "sc_follow", &[&target.name]);
                let follow = Button::new(RichText::new(&label).color(accent(ui)))
                    .min_size(vec2(0.0, 28.0))
                    .truncate();
                if ui
                    .add_enabled(data.active.is_none() && !state.paused, follow)
                    .on_hover_text(label)
                    .clicked()
                {
                    action = Some(Action::Follow(card.id));
                }
            }
        }
        if state.expanded == Some(card.id) {
            details(ui, lang, run);
        } else if run.state == Status::Failed {
            if let Some(line) = run.output.lines().rfind(|s| !s.trim().is_empty()) {
                ui.colored_label(ui.visuals().error_fg_color, crate::text::snippet(line, 180));
            }
        }
    }
    action
}

fn details(ui: &mut Ui, lang: Language, run: &Run) {
    ui.spacing_mut().item_spacing.y = 5.0;
    ui.separator();
    let date = match lang {
        Language::De => "%d.%m.%Y %H:%M:%S",
        Language::En => "%Y-%m-%d %H:%M:%S",
    };
    ui.label(format!(
        "{} · {}",
        run.started.format(date),
        format_elapsed(run.duration.as_millis() as i64)
    ));
    for (name, value) in &run.values {
        ui.add(
            Label::new(format!("{name} · {value}"))
                .wrap()
                .selectable(true),
        );
    }
    ui.horizontal(|ui| {
        ui.strong(tr(lang, "sc_output"));
        if icon_button(
            ui,
            mr::ICON_COPY,
            &tr(lang, "sc_copy"),
            false,
            !run.output.is_empty(),
        )
        .clicked()
        {
            ui.ctx().copy_text(run.output.clone());
        }
    });
    Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .inner_margin(8)
        .corner_radius(6)
        .show(ui, |ui| {
            if run.output.is_empty() {
                ui.weak(tr(lang, "sc_no_output"));
            } else {
                ScrollArea::vertical()
                    .id_salt("output")
                    .max_height(155.0)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        let text = RichText::new(run.output.trim_end()).monospace().size(12.0);
                        ui.add(Label::new(text).wrap().selectable(true));
                    });
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Theme;
    use crate::scripts::{Follow, Parameter};
    use egui::{Context, Event, Pos2, RawInput, Rect};

    #[derive(Default)]
    struct Panel {
        ctx: Context,
        cards: Vec<Script>,
        state: ViewState,
        data: Deck,
        lang: Language,
        text: Vec<(String, Pos2)>,
    }

    impl Panel {
        fn frame(&mut self, width: f32, click: Option<&str>) -> Option<Action> {
            let mut input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 720.0))),
                ..Default::default()
            };
            if let Some(label) = click {
                let pos = self.position(label);
                input.events.push(Event::PointerMoved(pos));
                for pressed in [true, false] {
                    input.events.push(Event::PointerButton {
                        pos,
                        pressed,
                        button: egui::PointerButton::Primary,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
            }
            let mut action = None;
            let output = self.ctx.run_ui(input, |ui| {
                action = show(ui, self.lang, &self.cards, &mut self.state, &mut self.data);
                assert!(ui.min_rect().width() <= width + 1.0, "overflow at {width}");
            });
            self.text = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => {
                        Some((t.galley.text().to_owned(), t.pos + t.galley.size() * 0.5))
                    }
                    _ => None,
                })
                .collect();
            output.drop_without_applying_deltas();
            action
        }

        fn position(&self, label: &str) -> Pos2 {
            self.text
                .iter()
                .find(|(t, _)| t.starts_with(label))
                .unwrap_or_else(|| panic!("missing {label} in {:?}", self.text))
                .1
        }

        fn pair() -> Self {
            let cards = (1..=2)
                .map(|id| Script {
                    id,
                    name: format!("Report {id}"),
                    path: std::env::temp_dir()
                        .join("sample.ps1")
                        .display()
                        .to_string(),
                    params: vec![
                        Parameter {
                            label: "Region".into(),
                            name: "Region".into(),
                            default: "West".into(),
                            ..Default::default()
                        },
                        Parameter {
                            label: "Format".into(),
                            name: "Format".into(),
                            default: "PDF".into(),
                            kind: ParamKind::Choice,
                            choices: vec!["PDF".into(), "CSV".into()],
                        },
                        Parameter {
                            label: "Server".into(),
                            name: "Server".into(),
                            default: "Test".into(),
                            kind: ParamKind::Fixed,
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                })
                .collect();
            let ctx = Context::default();
            egui_extras::install_image_loaders(&ctx);
            Self {
                ctx,
                cards,
                ..Default::default()
            }
        }
    }

    #[test]
    fn empty_deck_opens_editor_in_both_languages() {
        for (lang, add) in [
            (Language::De, "Skript hinzufügen"),
            (Language::En, "Add script"),
        ] {
            let mut panel = Panel {
                lang,
                ..Default::default()
            };
            panel.frame(360.0, None);
            panel.frame(360.0, Some(add));
            assert_eq!(panel.state.editor.as_ref().unwrap().id(), 0);
        }
    }

    #[test]
    fn cards_wrap_to_one_column_and_keep_inputs_visible() {
        let mut panel = Panel::pair();
        panel.cards[0].params[1].default = "X".repeat(240);
        panel.cards[0].params[1].choices.push("X".repeat(240));
        panel.cards[0].params[2].default = "Y".repeat(240);
        for theme in [Theme::Light, Theme::Dark] {
            crate::ui::theme::apply_theme(&panel.ctx, &theme);
            panel.frame(920.0, None);
            let a = panel.position("Report 1");
            let b = panel.position("Report 2");
            assert!(a.x < b.x && a.y == b.y);
            assert!(panel.position("Region").x < panel.position("Format").x);
            panel.frame(320.0, None);
            let a = panel.position("Report 1");
            let b = panel.position("Report 2");
            assert!(a.x == b.x && a.y < b.y);
            assert!(panel.position("Region").y < panel.position("Format").y);
        }
    }

    #[test]
    fn selecting_a_value_only_changes_its_own_card() {
        let mut panel = Panel::pair();
        panel.frame(920.0, None);
        panel.frame(920.0, Some("PDF"));
        panel.frame(920.0, None);
        panel.frame(920.0, Some("CSV"));
        assert_eq!(panel.data.inputs[&1], ["West", "CSV", "Test"]);
        assert_eq!(panel.data.inputs[&2], ["West", "PDF", "Test"]);
    }

    #[test]
    fn defaults_affect_one_card_and_starts_require_valid_values_and_idle_deck() {
        let mut panel = Panel::pair();
        panel.data.values_mut(&panel.cards[0])[0].clear();
        panel.data.values_mut(&panel.cards[1])[0] = "East".into();
        panel.frame(920.0, None);
        assert!(panel.frame(920.0, Some("Start")).is_none());
        panel.frame(920.0, Some("Defaults"));
        assert_eq!(panel.data.inputs[&1][0], "West");
        assert_eq!(panel.data.inputs[&2][0], "East");
        panel.frame(920.0, None);
        assert!(matches!(
            panel.frame(920.0, Some("Start")),
            Some(Action::Start(1))
        ));
        panel.data.active = Some(2);
        panel.frame(920.0, None);
        assert!(panel.frame(920.0, Some("Start")).is_none());
    }

    #[test]
    fn history_shows_actual_values_and_only_offers_current_successful_follow_up() {
        let mut panel = Panel::pair();
        panel.cards[0].follow = Some(Follow {
            card: 2,
            from: "Region".into(),
            to: "Region".into(),
        });
        panel.data.last.insert(
            1,
            Run {
                state: Status::Success,
                started: chrono::Local::now(),
                duration: std::time::Duration::from_secs(8),
                values: vec![("Region".into(), "North".into())],
                progress: None,
                output: "generated".into(),
                can_follow: true,
            },
        );
        panel.frame(920.0, None);
        panel.frame(920.0, Some("Succeeded"));
        panel.frame(920.0, None);
        assert!(panel.text.iter().any(|(t, _)| t.contains("North")));
        panel.position("generated");
        assert!(matches!(
            panel.frame(920.0, Some("Continue to")),
            Some(Action::Follow(1))
        ));
        panel.data.last.get_mut(&1).unwrap().can_follow = false;
        panel.frame(920.0, None);
        assert!(!panel.text.iter().any(|(t, _)| t.starts_with("Continue to")));
        panel.position("generated");
    }

    #[test]
    fn running_duration_is_visible_before_progress_and_failure_keeps_diagnostics() {
        let mut panel = Panel::pair();
        panel.lang = Language::De;
        panel.data.active = Some(2);
        panel.data.last.insert(
            2,
            Run {
                state: Status::Running,
                started: chrono::Local::now(),
                duration: std::time::Duration::from_secs(8),
                values: vec![],
                progress: None,
                output: String::new(),
                can_follow: false,
            },
        );
        panel.frame(920.0, None);
        panel.position("Läuft · 8s");
        let rows: Vec<_> = panel
            .text
            .iter()
            .filter(|(t, _)| t == "Region")
            .map(|(_, pos)| pos.y)
            .collect();
        assert_eq!(rows[0], rows[1], "the status must not shift the fields");
        assert!(!panel.text.iter().any(|(t, _)| t.contains('%')));
        panel.data.last.get_mut(&2).unwrap().progress = Some(45);
        panel.frame(920.0, None);
        assert!(panel.text.iter().any(|(t, _)| t.contains("45%")));
        let run = panel.data.last.get_mut(&2).unwrap();
        run.state = Status::Failed;
        run.output = "Starting\nMissing file".into();
        panel.data.active = None;
        panel.frame(920.0, None);
        panel.position("Fehlgeschlagen");
        assert!(panel.text.iter().any(|(t, _)| t.contains("Missing file")));
        assert!(!panel.text.iter().any(|(t, _)| t.contains('%')));
    }

    #[test]
    fn busy_deck_locks_edits_but_still_allows_other_cards_to_reset() {
        let mut panel = Panel::pair();
        panel.data.active = Some(2);
        panel.data.values_mut(&panel.cards[0])[0] = "East".into();
        panel.frame(920.0, None);
        panel.frame(920.0, Some("Defaults"));
        assert_eq!(panel.data.inputs[&1][0], "West");
        panel.frame(920.0, Some("Edit"));
        assert!(panel.state.editor.is_none());
        panel.frame(920.0, Some("Add script"));
        assert!(panel.state.editor.is_none());
    }

    #[test]
    fn focus_reveals_the_output_of_a_card_below_the_viewport() {
        let mut panel = Panel::pair();
        for id in 3..=23 {
            panel.cards.push(Script {
                id,
                name: format!("Report {id}"),
                ..panel.cards[0].clone()
            });
        }
        let invocation = panel.data.snapshot(&panel.cards, 23, panel.lang).unwrap();
        panel.frame(920.0, None);
        panel.frame(920.0, None);
        assert!(!panel.text.iter().any(|(t, _)| t == "Report 23"));
        panel.data.begin(&invocation);
        panel.data.last.get_mut(&23).unwrap().output = "Collecting".into();
        for _ in 0..30 {
            panel.frame(920.0, None);
        }
        assert!((0.0..720.0).contains(&panel.position("Report 23").y));
        assert!((0.0..720.0).contains(&panel.position("Collecting").y));
    }

    #[test]
    fn status_navigation_keeps_the_editor_draft() {
        let mut panel = Panel::pair();
        panel.frame(920.0, None);
        panel.frame(920.0, Some("Edit"));
        assert_eq!(panel.state.editor.as_ref().unwrap().id(), 1);
        panel.data.focus = Some(2);
        panel.frame(920.0, None);
        assert_eq!(panel.data.focus, None);
        panel.position("Report 2");
        assert!(panel.state.paused);
        assert!(panel.frame(920.0, Some("Start")).is_none());
        panel.frame(920.0, Some("Resume editing"));
        assert!(!panel.state.paused);
        assert_eq!(panel.state.editor.as_ref().unwrap().id(), 1);
    }
}
