//! Entwurf einer Skriptkarte. Erst „Speichern“ gibt die geprüfte Definition zurück.

use crate::i18n::{tr, tr_fmt, Language};
use crate::scripts::{Follow, ParamKind, Parameter, Script};
use crate::ui::icons::{ICON_FOLDER, ICON_PLUS, ICON_TRASH};
use crate::ui::widgets::{culled, icon_button, icon_image};
use egui::{Button, ComboBox, Frame, RichText, ScrollArea, TextEdit, Ui};
use std::sync::mpsc;

pub(super) enum EditAction {
    Cancel,
    Save(Script),
    Remove(u64),
}

pub(super) struct Editor {
    draft: Script,
    picker: Option<mpsc::Receiver<Option<String>>>,
    removing: bool,
    show_errors: bool,
    first_frame: bool,
}

impl Editor {
    pub(super) fn new(script: Script) -> Self {
        Self {
            draft: script,
            picker: None,
            removing: false,
            show_errors: false,
            first_frame: true,
        }
    }

    pub(super) fn id(&self) -> u64 {
        self.draft.id
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        lang: Language,
        cards: &[Script],
    ) -> Option<EditAction> {
        self.poll_picker();
        if self.removing {
            let original = cards
                .iter()
                .find(|c| c.id == self.id())
                .unwrap_or(&self.draft);
            ui.heading(tr(lang, "se_remove"));
            ui.label(tr_fmt(lang, "se_confirm_remove", &[&original.name]));
            return ui
                .horizontal(|ui| {
                    if ui.button(tr(lang, "cancel")).clicked() {
                        self.removing = false;
                    }
                    let remove =
                        RichText::new(tr(lang, "remove")).color(ui.visuals().error_fg_color);
                    ui.button(remove)
                        .clicked()
                        .then_some(EditAction::Remove(self.id()))
                })
                .inner;
        }

        let new = self.id() == 0;
        let (save, cancel) = ui
            .horizontal(|ui| {
                ui.heading(tr(lang, if new { "se_new" } else { "se_edit" }));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let save = ui
                        .add_enabled(self.picker.is_none(), super::primary(ui, &tr(lang, "save")));
                    (save.clicked(), ui.button(tr(lang, "cancel")).clicked())
                })
                .inner
            })
            .inner;
        if cancel {
            return Some(EditAction::Cancel);
        }
        self.show_errors |= save;
        if self.show_errors {
            let script = self.definition();
            match script.validate(cards, lang) {
                Err(message) => {
                    ui.colored_label(ui.visuals().error_fg_color, message);
                }
                Ok(()) if save => return Some(EditAction::Save(script)),
                Ok(()) => self.show_errors = false,
            }
        }

        ui.add_space(6.);
        let mut scroll = ScrollArea::vertical()
            .id_salt(("script_editor", self.id()))
            .auto_shrink([false, true]);
        if self.first_frame {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show(ui, |ui| {
            Frame::group(ui.style())
                .fill(ui.visuals().window_fill())
                .corner_radius(9)
                .inner_margin(14)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    // Im hellen Theme haben Eingaben und Karte denselben Hintergrund.
                    let widgets = &mut ui.visuals_mut().widgets;
                    widgets.inactive.bg_stroke = widgets.noninteractive.bg_stroke;
                    let name = text_field(ui, &mut self.draft.name, tr(lang, "se_name"), "");
                    if self.first_frame && new {
                        name.request_focus();
                    }
                    self.first_frame = false;
                    ui.add_space(4.);
                    self.path_field(ui, lang);
                    ui.add_space(10.);
                    parameters(ui, lang, &mut self.draft.params);
                    ui.add_space(8.);
                    ui.separator();
                    ui.checkbox(&mut self.draft.confirm, tr(lang, "se_confirm"));
                    if self.draft.confirm {
                        let label = ui.label(tr(lang, "se_warning"));
                        ui.add(
                            TextEdit::multiline(&mut self.draft.warning)
                                .desired_width(f32::INFINITY)
                                .desired_rows(2),
                        )
                        .labelled_by(label.id);
                    }
                    ui.add_space(8.);
                    follow_up(ui, lang, &mut self.draft, cards);
                    if !new {
                        ui.add_space(8.);
                        ui.separator();
                        let remove =
                            RichText::new(tr(lang, "se_remove")).color(ui.visuals().error_fg_color);
                        self.removing = ui.button(remove).clicked();
                    }
                });
        });
        None
    }

    // Beim Typwechsel zurück zur Liste bleiben ungespeicherte Eingaben verfügbar.
    fn definition(&self) -> Script {
        let mut card = self.draft.clone();
        card.name = card.name.trim().into();
        card.path = card.path.trim().into();
        for param in &mut card.params {
            param.name = param.name.trim().into();
            param.label = param.label.trim().into();
            if param.kind == ParamKind::Choice {
                param.choices.retain(|v| !v.trim().is_empty());
            } else {
                param.choices.clear();
            }
        }
        card
    }

    fn poll_picker(&mut self) {
        let Some(rx) = &self.picker else { return };
        match rx.try_recv() {
            Ok(Some(path)) => self.draft.path = path,
            Err(mpsc::TryRecvError::Empty) => return,
            _ => {}
        }
        self.picker = None;
    }

    fn path_field(&mut self, ui: &mut Ui, lang: Language) {
        let label = ui.label(tr(lang, "se_file"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            if self.picker.is_some() {
                ui.spinner();
            } else if icon_button(ui, ICON_FOLDER, &tr(lang, "browse"), false, true).clicked() {
                let (tx, rx) = mpsc::channel();
                self.picker = Some(rx);
                let ctx = ui.ctx().clone();
                std::thread::spawn(move || {
                    let file = rfd::FileDialog::new()
                        .add_filter("PowerShell", &["ps1"])
                        .pick_file();
                    let _ = tx.send(file.and_then(|path| path.into_os_string().into_string().ok()));
                    ctx.request_repaint();
                });
            }
            ui.add_enabled(
                self.picker.is_none(),
                TextEdit::singleline(&mut self.draft.path)
                    .hint_text(tr(lang, "se_path"))
                    .desired_width(f32::INFINITY),
            )
            .labelled_by(label.id);
        });
    }
}

fn text_field(ui: &mut Ui, value: &mut String, title: String, hint: &str) -> egui::Response {
    let label = ui.label(title);
    ui.add(
        TextEdit::singleline(value)
            .hint_text(hint)
            .desired_width(f32::INFINITY),
    )
    .labelled_by(label.id)
}

fn parameters(ui: &mut Ui, lang: Language, params: &mut Vec<Parameter>) {
    ui.strong(tr(lang, "se_params"));
    ui.weak(tr(lang, "se_plaintext"));
    let mut remove = None;
    for (i, param) in params.iter_mut().enumerate() {
        let id = ui.make_persistent_id(("script_param", i));
        culled(ui, id, false, |ui| {
            ui.push_id(i, |ui| {
                ui.add_space(4.);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    let tooltip = tr_fmt(lang, "se_remove_param", &[&(i + 1).to_string()]);
                    if icon_button(ui, ICON_TRASH, &tooltip, false, true).clicked() {
                        remove = Some(i);
                    }
                    ui.vertical(|ui| parameter_fields(ui, lang, param));
                });
            });
        });
    }
    if let Some(i) = remove {
        params.remove(i);
    }
    ui.add_space(6.);
    let plus = icon_image(ICON_PLUS, 14., ui.visuals().text_color());
    if ui
        .add(Button::image_and_text(plus, tr(lang, "se_add_param")))
        .clicked()
    {
        params.push(Parameter::default());
    }
}

fn parameter_fields(ui: &mut Ui, lang: Language, param: &mut Parameter) {
    let columns = if ui.available_width() >= 640. { 4 } else { 2 };
    ui.columns(columns, |fields| {
        text_field(&mut fields[0], &mut param.label, tr(lang, "se_label"), "");
        text_field(
            &mut fields[1],
            &mut param.name,
            tr(lang, "se_name_ps"),
            &tr(lang, "se_no_dash"),
        );
        let kind = &mut fields[columns - 2];
        let label = kind.label(tr(lang, "se_type"));
        let type_name = |k| {
            tr(
                lang,
                match k {
                    ParamKind::Text => "se_text",
                    ParamKind::Choice => "se_choice",
                    ParamKind::Fixed => "se_fixed",
                },
            )
        };
        ComboBox::from_id_salt("type")
            .width(kind.available_width())
            .truncate()
            .selected_text(type_name(param.kind))
            .show_ui(kind, |ui| {
                for k in [ParamKind::Text, ParamKind::Choice, ParamKind::Fixed] {
                    ui.selectable_value(&mut param.kind, k, type_name(k));
                }
            })
            .response
            .labelled_by(label.id);
        let default = &mut fields[columns - 1];
        if param.kind == ParamKind::Choice {
            select_name(
                default,
                lang,
                "se_default",
                "se_choose",
                &mut param.default,
                param
                    .choices
                    .iter()
                    .filter(|v| !v.trim().is_empty())
                    .map(String::as_str),
            );
        } else {
            text_field(default, &mut param.default, tr(lang, "se_default"), "");
        }
    });
    if param.kind == ParamKind::Choice {
        let label = ui.label(tr(lang, "se_choices"));
        // Ein Eintrag je Zeile lässt Leerzeichen und Kommas unverändert.
        let mut list = param.choices.join("\n");
        if ui
            .add(
                TextEdit::multiline(&mut list)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY),
            )
            .labelled_by(label.id)
            .changed()
        {
            param.choices = list.split('\n').map(str::to_owned).collect();
        }
    }
}

fn select_name<'a>(
    ui: &mut Ui,
    lang: Language,
    title: &str,
    prompt: &str,
    selected: &mut String,
    items: impl Iterator<Item = &'a str>,
) {
    let label = ui.label(tr(lang, title));
    let text = if selected.is_empty() {
        tr(lang, prompt)
    } else {
        selected.clone()
    };
    ComboBox::from_id_salt(title)
        .selected_text(text)
        .width(ui.available_width())
        .truncate()
        .show_ui(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            for name in items {
                if ui.selectable_label(selected == name, name).clicked() {
                    *selected = name.to_owned();
                }
            }
        })
        .response
        .labelled_by(label.id);
}

fn follow_up(ui: &mut Ui, lang: Language, script: &mut Script, cards: &[Script]) {
    let label = ui.strong(tr(lang, "se_next"));
    let none = tr(lang, "se_none");
    let id = script.id;
    let mut targets = cards
        .iter()
        .filter(|card| card.id != id && card.params.iter().any(|p| p.kind != ParamKind::Fixed));
    let current = script.follow.as_ref().map(|f| f.card);
    if current.is_none() && targets.clone().next().is_none() {
        ui.weak(tr(lang, "se_no_targets"));
        return;
    }
    let mut next = current;
    let selected = match current {
        None => none.clone(),
        Some(id) => targets
            .clone()
            .find(|c| c.id == id)
            .map(|c| c.name.clone())
            .unwrap_or_else(|| tr(lang, "se_missing")),
    };
    ComboBox::from_id_salt("follow")
        .width(ui.available_width())
        .truncate()
        .selected_text(selected)
        .show_ui(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            ui.selectable_value(&mut next, None, none);
            for card in targets.clone() {
                ui.selectable_value(&mut next, Some(card.id), &card.name);
            }
        })
        .response
        .labelled_by(label.id);
    if next != current {
        script.follow = next.map(|card| Follow {
            card,
            ..Default::default()
        });
    }
    let Some(link) = &mut script.follow else {
        return;
    };
    let Some(target) = targets.find(|card| card.id == link.card) else {
        return;
    };
    ui.columns_const(|[from, to]| {
        select_name(
            from,
            lang,
            "se_from",
            "se_from_prompt",
            &mut link.from,
            script
                .params
                .iter()
                .map(|p| p.name.trim())
                .filter(|name| !name.is_empty()),
        );
        select_name(
            to,
            lang,
            "se_to",
            "se_to_prompt",
            &mut link.to,
            target
                .params
                .iter()
                .filter(|p| p.kind != ParamKind::Fixed)
                .map(|p| p.name.as_str()),
        );
    });
    ui.weak(tr(lang, "se_transfer"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2, Context, Event, Pos2, RawInput, Rect};
    use std::collections::HashMap;

    fn card(id: u64, name: &str, parameter: &str) -> Script {
        Script {
            id,
            name: name.into(),
            path: if cfg!(windows) {
                "C:/demo/report.ps1"
            } else {
                "/demo/report.ps1"
            }
            .into(),
            params: vec![Parameter {
                name: parameter.into(),
                label: "Format".into(),
                default: "CSV".into(),
                ..Parameter::default()
            }],
            ..Script::default()
        }
    }

    struct Page {
        ctx: Context,
        editor: Editor,
        cards: Vec<Script>,
        lang: Language,
        width: f32,
        widgets: HashMap<String, Pos2>,
    }

    impl Page {
        fn new(script: Script, lang: Language, width: f32) -> Self {
            let ctx = Context::default();
            ctx.enable_accesskit();
            egui_extras::install_image_loaders(&ctx);
            Self {
                ctx,
                editor: Editor::new(script.clone()),
                cards: vec![script],
                lang,
                width,
                widgets: HashMap::new(),
            }
        }

        fn frame(&mut self, events: Vec<Event>) -> Option<EditAction> {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(self.width, 560.))),
                events,
                ..Default::default()
            };
            let mut action = None;
            let mut output = self.ctx.run_ui(input, |ui| {
                action = self.editor.show(ui, self.lang, &self.cards);
            });
            output.textures_delta.clear();
            self.widgets.clear();
            for (_, node) in &output
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
            {
                if let (Some(text), Some(r)) = (node.label().or(node.value()), node.bounds()) {
                    assert!(
                        r.x1 <= self.width as f64 + 1.,
                        "{text} outside editor: {r:?}"
                    );
                    self.widgets.insert(
                        text.into(),
                        pos2(((r.x0 + r.x1) * 0.5) as f32, ((r.y0 + r.y1) * 0.5) as f32),
                    );
                }
            }
            action
        }

        fn click(&mut self, text: &str) -> Option<EditAction> {
            self.frame(vec![]);
            self.frame(vec![]);
            let pos = *self
                .widgets
                .get(text)
                .unwrap_or_else(|| panic!("{text} missing: {:?}", self.widgets.keys()));
            let mut events = vec![Event::PointerMoved(pos)];
            for pressed in [true, false] {
                events.push(Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            self.frame(events)
        }
    }

    #[test]
    fn long_parameter_list_scrolls_to_the_last_field_with_save_in_reach() {
        let mut script = card(1, "Report", "Type");
        script.params = (1..=24)
            .map(|i| Parameter {
                name: format!("Source{i}"),
                label: format!("Input {i}"),
                default: "demo".into(),
                ..Default::default()
            })
            .collect();
        let mut page = Page::new(script, Language::En, 920.);
        page.frame(vec![]);
        let save = page.widgets["Save"];
        assert!(page.widgets["Remove card"].y > 560.);
        page.frame(vec![
            Event::PointerMoved(pos2(460., 280.)),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Page,
                delta: vec2(0., -5.),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        for _ in 0..10 {
            page.frame(vec![]);
        }
        assert_eq!(page.widgets["Save"], save);
        assert!(page.widgets["Remove card"].y < 560.);
        assert!(page.click("Remove parameter 24").is_none());
        let Some(EditAction::Save(saved)) = page.click("Save") else {
            panic!()
        };
        assert_eq!(saved.params.len(), 23);
        assert_eq!(saved.params.last().unwrap().name, "Source23");
    }

    #[test]
    fn add_remove_and_cancel_only_change_the_draft() {
        let mut page = Page::new(card(1, "Report", "Type"), Language::En, 380.);
        assert!(page.click("Add parameter").is_none());
        assert_eq!(page.editor.draft.params.len(), 2);
        assert!(page.click("Remove parameter 1").is_none());
        assert_eq!(page.editor.draft.params.len(), 1);
        assert!(page.editor.draft.params[0].name.is_empty());
        assert!(matches!(page.click("Cancel"), Some(EditAction::Cancel)));
        assert_eq!(page.cards[0].params[0].name, "Type");
    }

    #[test]
    fn choice_requires_a_listed_default_and_preserves_special_characters() {
        let mut script = card(0, " Report ", " Type ");
        script.params[0].choices = vec!["PDF".into(), "Grün, groß".into()];
        let mut page = Page::new(script, Language::De, 920.);
        page.cards.clear();
        assert!(page.click("Text").is_none());
        assert!(page.click("Auswahlliste").is_none());
        assert!(page.click("Speichern").is_none());
        assert!(!page.widgets.contains_key("Karte entfernen"));
        assert!(page.click("CSV").is_none());
        assert!(page.click("Grün, groß").is_none());
        let Some(EditAction::Save(saved)) = page.click("Speichern") else {
            panic!()
        };
        assert_eq!(saved.name, "Report");
        assert_eq!(saved.params[0].name, "Type");
        assert_eq!(saved.params[0].default, "Grün, groß");
        assert_eq!(saved.params[0].choices, ["PDF", "Grün, groß"]);
    }

    #[test]
    fn no_eligible_target_explains_how_to_add_one_but_stale_links_can_be_cleared() {
        let mut page = Page::new(card(7, "Report", "Output"), Language::En, 920.);
        page.frame(vec![]);
        assert!(page
            .widgets
            .contains_key(&tr(Language::En, "se_no_targets")));
        page.editor.draft.follow = Some(Follow {
            card: 8,
            from: "Output".into(),
            to: "Input".into(),
        });
        assert!(page.click("Save").is_none());
        assert!(page.click("Unavailable card").is_none());
        assert!(page.click("None").is_none());
        let Some(EditAction::Save(saved)) = page.click("Save") else {
            panic!()
        };
        assert_eq!(saved.follow, None);
    }

    #[test]
    fn follow_maps_parameter_names_and_excludes_self_and_fixed_destinations() {
        for (lang, width) in [(Language::De, 320.), (Language::En, 920.)] {
            let mut page = Page::new(card(7, "Report", "Output"), lang, width);
            page.editor.draft.name = "Report 2".into();
            let mut target = card(8, "Print", "Input");
            let mut locked = card(9, "Locked", "Constant");
            locked.params[0].kind = ParamKind::Fixed;
            target.params.push(locked.params[0].clone());
            page.cards.extend([target, locked]);
            assert!(page.click(&tr(lang, "se_none")).is_none());
            page.frame(vec![]);
            assert!(!page.widgets.contains_key("Report"));
            assert!(!page.widgets.contains_key("Locked"));
            assert!(page.click("Print").is_none());
            assert!(page.click(&tr(lang, "se_from_prompt")).is_none());
            assert!(page.click("Output").is_none());
            assert!(page.click(&tr(lang, "se_to_prompt")).is_none());
            page.frame(vec![]);
            assert!(!page.widgets.contains_key("Constant"));
            assert!(page.click("Input").is_none());
            let Some(EditAction::Save(saved)) = page.click(&tr(lang, "save")) else {
                panic!()
            };
            assert_eq!(
                saved.follow,
                Some(Follow {
                    card: 8,
                    from: "Output".into(),
                    to: "Input".into()
                })
            );
        }
    }

    #[test]
    fn picker_is_nonblocking_and_cancel_preserves_path() {
        let mut page = Page::new(card(1, "Report", "Type"), Language::En, 380.);
        let (tx, rx) = mpsc::channel();
        page.editor.picker = Some(rx);
        assert!(page.click("Save").is_none());
        tx.send(None).unwrap();
        page.frame(vec![]);
        assert_eq!(page.editor.draft.path, page.cards[0].path);
        let (tx, rx) = mpsc::channel();
        page.editor.picker = Some(rx);
        tx.send(Some("new file.ps1".into())).unwrap();
        page.frame(vec![]);
        assert_eq!(page.editor.draft.path, "new file.ps1");
    }

    #[test]
    fn confirmation_needs_a_warning_and_text_fields_drop_stale_choices() {
        let mut page = Page::new(card(1, "Report", "Type"), Language::En, 380.);
        page.editor.draft.params[0].choices.push("PDF".into());
        assert!(page.click("Confirm before each run").is_none());
        assert!(page.click("Save").is_none());
        page.editor.draft.warning = "Overwrites files".into();
        let Some(EditAction::Save(saved)) = page.click("Save") else {
            panic!()
        };
        assert!(saved.confirm);
        assert_eq!(saved.warning, "Overwrites files");
        assert!(saved.params[0].choices.is_empty());
    }

    #[test]
    fn removing_an_existing_card_requires_a_second_action() {
        let mut page = Page::new(card(7, "Report", "Output"), Language::En, 380.);
        assert!(page.click("Remove card").is_none());
        assert!(page.click("Cancel").is_none());
        assert!(page.click("Remove card").is_none());
        assert!(matches!(page.click("Remove"), Some(EditAction::Remove(7))));
    }
}
