//! Ansicht „AI Sessions“: oben die offenen Sessions mit Live-Status,
//! darunter alle übrigen in einer Liste, neueste zuerst.

use crate::claude_live::{open_matches_search, LiveSession, LiveStatus, OpenSession};
use crate::claude_preview::{PreviewItem, PreviewRole};
use crate::claude_sessions::{session_matches_search, Provider, SessionEntry};
use crate::config::AppConfig;
use crate::git::SolutionFile;
use crate::gitlab::time::relative_time;
use crate::i18n::{tr, tr_fmt, Language};
use crate::scanner::scan_solutions_for_repo;
use crate::ui::claude_anim::{
    brighten, format_elapsed, paint_check, paint_pulse_dot, paint_star, seed_of, shimmer_job,
    status_color, verb,
};
use crate::ui::search_field::search_field;
use crate::ui::theme::mr_palette;
use crate::ui::theme::COLOR_MUTED;
use crate::ui::widgets::{culled, hover_outline};
use egui::{FontId, Popup, PopupCloseBehavior, RichText, Ui, Vec2};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::ui::icons::{
    agent_icon_for, ICON_CHEVRON_DOWN, ICON_CHEVRON_UP, ICON_FOLDER, ICON_GIT_BRANCH,
    ICON_GIT_COMMIT, ICON_STAR, ICON_STAR_FILL, ICON_TERMINAL,
};

/// Was der Nutzer in der Ansicht ausgelöst hat.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ClaudeSessionActions {
    /// Pfadanzeige für offene und vergangene Sessions speichern.
    pub full_paths: Option<bool>,
    /// Startordner zum Fortsetzen, zugeordnetes Repo für die Nutzung.
    pub resume: Option<SessionEntry>,
    /// Terminal der laufenden Instanz (PID) nach vorne holen
    pub focus: Option<u32>,
    /// Terminal einer offenen Codex-Session über die Session-ID suchen.
    pub focus_codex: Option<String>,
    /// (Repo, IDE-ID, zu öffnender Pfad) wie in der Repo-Liste
    pub ide_open: Option<(PathBuf, String, PathBuf)>,
    /// Shell im Ordner öffnen
    pub shell_open: Option<PathBuf>,
    /// Ordner im Explorer öffnen
    pub explorer_open: Option<PathBuf>,
    /// Vorschau der Session (ID) auf- bzw. zuklappen
    pub toggle_preview: Option<String>,
    /// Favorit (Session-ID) setzen bzw. entfernen
    pub toggle_favorite: Option<String>,
    /// (Repo des Profils, Solution relativ) bevorzugen bzw. nicht mehr
    pub toggle_favorite_solution: Option<(PathBuf, PathBuf)>,
}

impl ClaudeSessionActions {
    pub(super) fn focus_session(&mut self, live: &LiveSession) {
        match Provider::from_key(&live.session_id) {
            Provider::Claude => self.focus = Some(live.pid),
            Provider::Codex => self.focus_codex = Some(live.session_id.clone()),
        }
    }
}

#[derive(Default)]
pub struct SessionFilters {
    provider: Option<Provider>,
    favorites_only: bool,
}

impl SessionFilters {
    fn apply(
        &self,
        open: &mut Vec<&OpenSession>,
        history: &mut Vec<&SessionEntry>,
        favorites: &[String],
    ) {
        if self.provider.is_none() && !self.favorites_only {
            return;
        }
        let matches = |id: &String| {
            self.provider.is_none_or(|p| p == Provider::from_key(id))
                && (!self.favorites_only || favorites.contains(id))
        };
        open.retain(|o| matches(&o.live.session_id));
        history.retain(|e| matches(&e.session.id));
    }
}

/// Sichtbare offene Sessions und übrige Sessions (ohne die offenen), jeweils
/// nach Suche gefiltert; Reihenfolge bleibt, nur Favoriten (Session-IDs in
/// `favorites`) stehen zuerst.
pub fn visible_lists<'a>(
    open: &'a [OpenSession],
    entries: &'a [SessionEntry],
    query: &str,
    favorites: &[String],
) -> (Vec<&'a OpenSession>, Vec<&'a SessionEntry>) {
    let query = query.trim();
    let open_ids: HashSet<&str> = open.iter().map(|o| o.live.session_id.as_str()).collect();
    let open_hits = open
        .iter()
        .filter(|o| query.is_empty() || open_matches_search(o, query))
        .collect();
    let mut rest: Vec<&SessionEntry> = entries
        .iter()
        .filter(|e| !open_ids.contains(e.session.id.as_str()))
        .filter(|e| query.is_empty() || session_matches_search(e, query))
        .collect();
    // Stabil: Favoriten nach vorn, Reihenfolge sonst unverändert
    if !favorites.is_empty() {
        let favorites: HashSet<_> = favorites.iter().collect();
        rest.sort_by_key(|e| !favorites.contains(&e.session.id));
    }
    (open_hits, rest)
}

/// Eingaben der Ansicht.
pub struct ViewData<'a> {
    pub open: &'a [OpenSession],
    pub entries: &'a [SessionEntry],
    pub scanning: bool,
    /// Sprache, IDEs und Profile (Buttons der offenen Sessions)
    pub config: &'a AppConfig,
    /// Unix-Millisekunden (Laufzeiten)
    pub now_ms: i64,
    /// Aufgeklappte Vorschauen (Session-IDs) und ihre Einträge
    pub expanded: &'a HashSet<String>,
    pub previews: &'a HashMap<String, Vec<PreviewItem>>,
}

/// Zeichnet die Ansicht.
pub fn show_claude_sessions(
    ui: &mut Ui,
    data: &ViewData,
    search: &mut String,
    filters: &mut SessionFilters,
    actions: &mut ClaudeSessionActions,
) {
    let ViewData {
        open,
        entries,
        scanning,
        config,
        now_ms,
        expanded,
        previews,
    } = *data;
    let lang = config.language;
    let mut open_hits = Vec::new();
    let mut rest = Vec::new();
    ui.horizontal_wrapped(|ui| {
        search_field(
            ui,
            "claude_sessions_search",
            &tr(lang, "claude_search_hint"),
            search,
            lang,
        );
        (open_hits, rest) = visible_lists(open, entries, search, &config.favorite_sessions);
        let counts = |p: Provider| {
            rest.iter()
                .filter(|e| Provider::from_key(&e.session.id) == p)
                .count()
        };
        let codex = open_hits
            .iter()
            .filter(|o| Provider::from_key(&o.live.session_id) == Provider::Codex)
            .count()
            + counts(Provider::Codex);
        let claude = open_hits.len() + rest.len() - codex;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            ui.selectable_value(
                &mut filters.provider,
                None,
                format!("{}  {}", tr(lang, "ai_all"), claude + codex),
            );
            ui.selectable_value(
                &mut filters.provider,
                Some(Provider::Claude),
                format!("Claude  {claude}"),
            );
            ui.selectable_value(
                &mut filters.provider,
                Some(Provider::Codex),
                format!("Codex  {codex}"),
            )
            .on_hover_text(tr(lang, "ai_history_hint"));
        });
        let icon = if filters.favorites_only {
            ICON_STAR_FILL
        } else {
            ICON_STAR
        };
        if ui
            .add(
                egui::Button::image_and_text(
                    egui::Image::new(icon)
                        .fit_to_exact_size(Vec2::splat(13.0))
                        .tint(ui.visuals().text_color()),
                    tr(lang, "ai_favorites"),
                )
                .selected(filters.favorites_only),
            )
            .clicked()
        {
            filters.favorites_only = !filters.favorites_only;
        }
        let mut full_paths = config.ai_full_paths;
        if ui
            .checkbox(&mut full_paths, tr(lang, "ai_full_paths"))
            .changed()
        {
            actions.full_paths = Some(full_paths);
        }
    });
    if open.is_empty() && entries.is_empty() {
        show_empty(ui, scanning, lang);
        return;
    }
    filters.apply(&mut open_hits, &mut rest, &config.favorite_sessions);
    ui.add_space(6.0);
    if open_hits.iter().any(|o| o.live.status.animated()) {
        // Flüssig nur im Vordergrund; sonst reicht ein grober Takt, statt
        // stundenlang 20 Bilder pro Sekunde für ein Fenster im Hintergrund
        let focused = ui.ctx().input(|i| i.viewport().focused.unwrap_or(true));
        let ms = if focused { 50 } else { 500 };
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(ms));
    }
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(4.0);
            if open_hits.is_empty() && rest.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(30.0);
                    ui.label(
                        RichText::new(if search.is_empty() {
                            tr(lang, "ai_filtered_empty")
                        } else {
                            tr_fmt(lang, "claude_no_matches", &[search])
                        })
                        .size(13.0)
                        .weak(),
                    );
                });
                return;
            }
            if !open_hits.is_empty() {
                let title = tr_fmt(lang, "claude_open_section", &[&open_hits.len().to_string()]);
                egui::CollapsingHeader::new(RichText::new(title).size(13.0).strong())
                    .id_salt("claude_open_section")
                    .default_open(true)
                    .show_unindented(ui, |ui| {
                        ui.add_space(4.0);
                        for o in &open_hits {
                            let preview = Preview::of(&o.live.session_id, expanded, previews);
                            culled(
                                ui,
                                open_card_id(o).with(config.ai_full_paths),
                                false,
                                |ui| show_open_card(ui, o, config, now_ms, preview, actions),
                            );
                            ui.add_space(6.0);
                        }
                    });
                ui.add_space(4.0);
                ui.separator();
                ui.add_space(4.0);
            }
            if !rest.is_empty() {
                let title = tr_fmt(lang, "claude_all_section", &[&rest.len().to_string()]);
                let now_secs = now_ms / 1000;
                egui::CollapsingHeader::new(RichText::new(title).size(13.0).strong())
                    .id_salt("claude_all_section")
                    .default_open(true)
                    .show_unindented(ui, |ui| {
                        ui.add_space(4.0);
                        for e in &rest {
                            let preview = Preview::of(&e.session.id, expanded, previews);
                            culled(ui, card_id(e).with(config.ai_full_paths), false, |ui| {
                                show_session_card(ui, e, config, now_secs, preview, actions)
                            });
                            ui.add_space(6.0);
                        }
                    });
            }
            ui.add_space(12.0);
        });
}

fn show_empty(ui: &mut Ui, scanning: bool, lang: Language) {
    ui.vertical_centered(|ui| {
        ui.add_space(60.0);
        if scanning {
            ui.spinner();
            ui.add_space(8.0);
            ui.label(RichText::new(tr(lang, "claude_scanning")).size(13.0).weak());
            return;
        }
        ui.label(
            RichText::new(tr(lang, "claude_none_found"))
                .size(16.0)
                .color(COLOR_MUTED),
        );
        ui.add_space(8.0);
        // Nur der Pfad, ohne Zugriff auf die Platte (läuft je Frame)
        let dir = [
            crate::claude_sessions::claude_config_dir().map(|p| p.join("projects")),
            crate::codex_sessions::codex_home().map(|p| p.join("sessions")),
        ]
        .into_iter()
        .flatten()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(" · ");
        ui.label(
            RichText::new(tr_fmt(lang, "claude_none_hint", &[&dir]))
                .size(12.0)
                .color(egui::Color32::from_rgb(130, 130, 130)),
        );
    });
}

pub(super) fn provider_label(ui: &mut Ui, provider: Provider) {
    let color = match (provider, ui.visuals().dark_mode) {
        (Provider::Claude, true) => egui::Color32::from_rgb(255, 173, 139),
        (Provider::Claude, false) => egui::Color32::from_rgb(161, 65, 21),
        (Provider::Codex, true) => egui::Color32::from_rgb(130, 216, 198),
        (Provider::Codex, false) => egui::Color32::from_rgb(0, 104, 89),
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        ui.add(
            egui::Image::new(agent_icon_for(provider.agent_id()))
                .fit_to_exact_size(Vec2::splat(14.))
                .bg_fill(color),
        );
        ui.label(RichText::new(provider.label()).size(12.).color(color));
    });
}

fn session_title(ui: &mut Ui, title: &str, id: &str, actions: &mut ClaudeSessionActions) {
    if ui
        .add(
            egui::Label::new(RichText::new(title).size(13.0).strong())
                .truncate()
                .sense(egui::Sense::click()),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        actions.toggle_preview = Some(id.to_string());
    }
}

/// Id der Klickfläche einer Session-Karte.
pub(crate) fn card_id(entry: &SessionEntry) -> egui::Id {
    egui::Id::unique(("claude_card", &entry.session.cwd, &entry.session.id))
}

/// Id der Klickfläche einer offenen Karte.
pub(crate) fn open_card_id(o: &OpenSession) -> egui::Id {
    egui::Id::unique(("claude_open_card", o.live.pid, &o.live.session_id))
}

/// Karte im Stil der Repo-Karte. Die Klickfläche wird VOR dem Inhalt
/// registriert (Rechteck des vorigen Frames), damit Buttons im Inhalt darüber
/// liegen und Hover/Tooltip behalten. Liefert, ob der Kartenkörper geklickt
/// wurde.
/// `header` ist klickbar, `below` (die Vorschau) nicht: dort soll ein Klick
/// zum Lesen oder Markieren keine Session starten.
fn clickable_card(
    ui: &mut Ui,
    id: egui::Id,
    stroke: egui::Stroke,
    tooltip: &str,
    header: impl FnOnce(&mut Ui),
    below: impl FnOnce(&mut Ui),
) -> bool {
    let rect_key = id.with("rect");
    let response = ui
        .ctx()
        .data(|d| d.get_temp::<egui::Rect>(rect_key))
        .map(|rect| ui.interact(rect, id, egui::Sense::click()));

    let frame = egui::Frame::new()
        .fill(ui.visuals().widgets.inactive.bg_fill)
        .stroke(stroke)
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(12, 10));
    let card = frame.show(ui, |ui| {
        // Alle Karten gleich breit: so breit wie das Fenster erlaubt
        ui.set_min_width(ui.available_width());
        // Markierbare Labels würden den Klick auf die Karte abfangen
        let selectable = ui.style().interaction.selectable_labels;
        ui.style_mut().interaction.selectable_labels = false;
        let header_bottom = ui.scope(header).response.rect.max.y;
        ui.style_mut().interaction.selectable_labels = selectable;
        let before = ui.min_rect().max.y;
        below(ui);
        (ui.min_rect().max.y > before).then_some(header_bottom)
    });
    // Mit Vorschau endet die Klickfläche unter dem Kopf der Karte
    let mut click_rect = card.response.rect;
    if let Some(bottom) = card.inner {
        click_rect.max.y = click_rect.max.y.min(bottom + 4.0);
    }
    ui.ctx().data_mut(|d| d.insert_temp(rect_key, click_rect));

    let Some(response) = response else {
        // Erster Frame: Rechteck erst jetzt bekannt, nächster Frame übernimmt
        ui.ctx().request_repaint();
        return false;
    };
    let response = response.on_hover_text(tooltip);
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.clicked()
}

/// Fußzeile: Ort · Branch · Zeit (leere Teile entfallen).
fn footer(
    ui: &mut Ui,
    place: &str,
    full_path: Option<&Path>,
    branch: Option<&str>,
    time: Option<String>,
) {
    ui.horizontal_wrapped(|ui| {
        let place = full_path.map_or_else(|| place.into(), |p| p.to_string_lossy());
        ui.add(egui::Label::new(RichText::new(place).size(11.0).weak()).wrap());
        if let Some(branch) = branch {
            ui.label(RichText::new("·").size(11.0).weak());
            ui.add(
                egui::Image::new(ICON_GIT_BRANCH)
                    .fit_to_exact_size(Vec2::splat(12.0))
                    .tint(ui.visuals().weak_text_color()),
            );
            ui.label(RichText::new(branch).size(11.0).weak());
        }
        if let Some(time) = time {
            ui.label(RichText::new("·").size(11.0).weak());
            ui.label(RichText::new(time).size(11.0).weak());
        }
    });
}

/// Vorschau-Zustand einer Karte.
#[derive(Clone, Copy)]
enum Preview<'a> {
    Collapsed,
    /// Aufgeklappt; `None` = wird noch geladen
    Expanded(Option<&'a [PreviewItem]>),
}

impl<'a> Preview<'a> {
    fn of(
        id: &str,
        expanded: &HashSet<String>,
        previews: &'a HashMap<String, Vec<PreviewItem>>,
    ) -> Self {
        if expanded.contains(id) {
            Preview::Expanded(previews.get(id).map(Vec::as_slice))
        } else {
            Preview::Collapsed
        }
    }
}

/// Auf-/Zuklapp-Button der Vorschau; setzt `actions.toggle_preview`.
fn preview_toggle(
    ui: &mut Ui,
    id: &str,
    preview: Preview,
    lang: Language,
    actions: &mut ClaudeSessionActions,
) {
    let (icon, tip) = match preview {
        Preview::Collapsed => (ICON_CHEVRON_DOWN, "claude_preview_show"),
        Preview::Expanded(_) => (ICON_CHEVRON_UP, "claude_preview_hide"),
    };
    let image = egui::Image::new(icon)
        .fit_to_exact_size(Vec2::splat(16.0))
        .tint(ui.visuals().text_color());
    let tip = tr(lang, tip);
    let resp = ui.add(egui::Button::image(image)).on_hover_text(&tip);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &tip));
    hover_outline(ui, &resp);
    if resp.clicked() {
        actions.toggle_preview = Some(id.to_string());
    }
}

/// Titelzeile ohne Mindesthöhe, damit der Stern sie nicht höher macht als
/// den Titel.
fn title_row(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 0.0;
        ui.horizontal(add);
    });
}

/// Stern (☆/★) links in der Titelzeile; Klick setzt `toggle_favorite`.
/// Gibt zurück, ob geklickt wurde (dann gilt der Klick nicht der Karte).
fn favorite_star(
    ui: &mut Ui,
    id: &str,
    config: &AppConfig,
    actions: &mut ClaudeSessionActions,
) -> bool {
    ui.spacing_mut().button_padding = egui::Vec2::ZERO;
    let (source, tint, key) = if config.is_favorite_session(id) {
        let p = mr_palette(&config.theme, ui.visuals());
        (ICON_STAR_FILL, p.warn_icon, "repo_fav_remove")
    } else {
        (ICON_STAR, ui.visuals().weak_text_color(), "repo_fav_add")
    };
    let label = tr(config.language, key);
    let image = egui::Image::new(source)
        .fit_to_exact_size(Vec2::splat(14.0))
        .tint(tint);
    let resp = ui
        .add(egui::Button::image(image).frame(false))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
    let clicked = resp.on_hover_text(&label).clicked();
    if clicked {
        actions.toggle_favorite = Some(id.to_string());
    }
    clicked
}

/// Letzte Nachrichten unter dem Karteninhalt.
fn show_preview(ui: &mut Ui, preview: Preview, lang: Language, provider: Provider) {
    let Preview::Expanded(items) = preview else {
        return;
    };
    ui.add_space(6.0);
    ui.separator();
    let Some(items) = items else {
        ui.spinner();
        return;
    };
    if items.is_empty() {
        ui.label(
            RichText::new(tr(lang, "claude_preview_empty"))
                .size(11.5)
                .weak(),
        );
        return;
    }
    let you = tr(lang, "claude_preview_you");
    let claude_color = crate::ui::claude_anim::COLOR_BUSY;
    for item in items {
        ui.horizontal_top(|ui| {
            let (who, color) = match item.role {
                PreviewRole::User => (you.as_str(), ui.visuals().hyperlink_color),
                PreviewRole::Assistant => (provider.label(), claude_color),
                PreviewRole::Tool => ("", ui.visuals().weak_text_color()),
            };
            let label_width = 48.0;
            ui.allocate_ui_with_layout(
                Vec2::new(label_width, 0.0),
                egui::Layout::left_to_right(egui::Align::Min),
                |ui| {
                    ui.set_min_width(label_width);
                    ui.label(RichText::new(who).size(11.5).strong().color(color));
                },
            );
            let text = match item.role {
                PreviewRole::Tool => RichText::new(format!("→ {}", item.text))
                    .size(11.0)
                    .monospace()
                    .weak(),
                _ => RichText::new(&item.text).size(11.5),
            };
            ui.add(egui::Label::new(text).wrap());
        });
        ui.add_space(2.0);
    }
}

/// Session-Karte; Klick auf Karte oder „Fortsetzen“ setzt `actions.resume`.
fn show_session_card(
    ui: &mut Ui,
    entry: &SessionEntry,
    config: &AppConfig,
    now_secs: i64,
    preview: Preview,
    actions: &mut ClaudeSessionActions,
) {
    let lang = config.language;
    let session = &entry.session;
    let provider = Provider::from_key(&session.id);
    let stroke = egui::Stroke::new(1.0_f32, ui.visuals().widgets.inactive.fg_stroke.color);
    let tooltip = format!("{}\n{}", session.cwd, session.id);
    let mut button_clicked = false;
    let mut star_clicked = false;
    let card_clicked = clickable_card(
        ui,
        card_id(entry),
        stroke,
        &tooltip,
        |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let btn =
                        egui::Button::new(tr(lang, "claude_resume")).min_size(Vec2::new(92., 26.));
                    button_clicked = ui
                        .add(btn)
                        .on_hover_text(tr_fmt(
                            lang,
                            "claude_resume_tt",
                            &[session.resume_dir(), provider.label()],
                        ))
                        .clicked();
                    preview_toggle(ui, &session.id, preview, lang, actions);
                    ui.add_space(8.0);
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        title_row(ui, |ui| {
                            star_clicked = favorite_star(ui, &session.id, config, actions);
                            provider_label(ui, provider);
                            session_title(ui, &session.title, &session.id, actions);
                        });
                        if let Some(prompt) = &session.last_prompt {
                            ui.add(
                                egui::Label::new(RichText::new(prompt).size(11.5).weak())
                                    .truncate(),
                            );
                        }
                        footer(
                            ui,
                            &entry.repo_name,
                            config.ai_full_paths.then_some(entry.repo_path.as_path()),
                            session.git_branch.as_deref(),
                            Some(relative_time(session.last_activity, now_secs, lang)),
                        );
                    });
                });
            });
        },
        |ui| show_preview(ui, preview, lang, provider),
    );
    if button_clicked || (card_clicked && !star_clicked && actions.toggle_preview.is_none()) {
        actions.resume = Some(entry.clone());
    }
}

/// Statuszeile einer offenen Session mit Animation.
fn status_line(ui: &mut Ui, o: &OpenSession, lang: Language, now_ms: i64) {
    let t = ui.input(|i| i.time);
    let status = o.live.status;
    let color = status_color(status);
    // Ohne Zeitstempel in der Statusdatei (0) keine Dauer statt „48… h“
    let elapsed = if o.live.status_since_ms > 0 {
        format!("({})", format_elapsed(now_ms - o.live.status_since_ms))
    } else {
        String::new()
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        match status {
            LiveStatus::Busy | LiveStatus::Shell => {
                paint_star(ui, 14.0, t, color);
                let text = if Provider::from_key(&o.live.session_id) == Provider::Codex {
                    tr(lang, "codex_busy")
                } else if status == LiveStatus::Shell {
                    tr(lang, "claude_st_shell")
                } else {
                    format!("{}…", verb(lang, seed_of(&o.live.session_id), t))
                };
                let job = shimmer_job(&text, t, FontId::proportional(12.5), color, brighten(color));
                ui.label(job);
                ui.label(RichText::new(elapsed).size(11.0).weak());
            }
            LiveStatus::Waiting => {
                paint_pulse_dot(ui, 14.0, t, color);
                ui.label(
                    RichText::new(tr(lang, "claude_st_waiting"))
                        .size(12.5)
                        .strong()
                        .color(color),
                );
                ui.label(RichText::new(elapsed).size(11.0).weak());
            }
            LiveStatus::Open => {
                ui.label(RichText::new(tr(lang, "codex_open")).size(12.5).weak());
            }
            LiveStatus::Idle => {
                paint_check(ui, 14.0, color);
                ui.label(
                    RichText::new(tr(lang, "claude_st_idle"))
                        .size(12.5)
                        .color(color),
                );
            }
        }
        if let Some(dirty) = o.dirty {
            let (label, tooltip, color) = if dirty {
                ("ai_git_dirty", "dirty_tooltip", ui.visuals().warn_fg_color)
            } else {
                (
                    "ai_git_clean",
                    "clean_tooltip",
                    crate::ui::claude_anim::COLOR_IDLE,
                )
            };
            ui.add_space(4.0);
            ui.add(
                egui::Image::new(ICON_GIT_COMMIT)
                    .fit_to_exact_size(Vec2::splat(14.0))
                    .tint(color),
            )
            .on_hover_text(tr(lang, tooltip));
            ui.add(
                egui::Label::new(RichText::new(tr(lang, label)).size(11.5).color(color)).truncate(),
            )
            .on_hover_text(tr(lang, tooltip));
        }
    });
}

/// Icon-Button wie in der Repo-Liste (Rahmen beim Überfahren).
fn icon_button(ui: &mut Ui, image: egui::Image<'static>, tooltip: &str) -> bool {
    let resp = ui.add(egui::Button::image(image)).on_hover_text(tooltip);
    hover_outline(ui, &resp);
    resp.clicked()
}

/// IDE-, Shell- und Explorer-Buttons (rechts, Reihenfolge wie in der
/// Repo-Liste) nach dem Profil des Repos bzw. Ordners.
fn open_buttons(
    ui: &mut Ui,
    o: &OpenSession,
    config: &AppConfig,
    actions: &mut ClaudeSessionActions,
) {
    let lang = config.language;
    let cwd = PathBuf::from(&o.live.cwd);
    let repo = o.work_dir().to_owned();
    let profile = config.get_effective_profile_for_repo(o.profile_path.as_ref().unwrap_or(&repo));
    let tint = ui.visuals().text_color();
    let icon = |src: egui::ImageSource<'static>| {
        egui::Image::new(src)
            .fit_to_exact_size(Vec2::splat(18.0))
            .tint(tint)
    };
    if profile.show_explorer && icon_button(ui, icon(ICON_FOLDER), &tr(lang, "open_in_explorer")) {
        actions.explorer_open = Some(cwd.clone());
    }
    if profile.show_shell && icon_button(ui, icon(ICON_TERMINAL), &tr(lang, "open_in_shell")) {
        actions.shell_open = Some(cwd.clone());
    }
    let base = o.profile_path.clone().unwrap_or_else(|| repo.clone());
    for ide in profile.visible_ides().iter().take(4).rev() {
        let tooltip = format!("{} {}", tr(lang, "open_in"), ide.display_name);
        let resp = ui
            .add(egui::Button::image(crate::ui::icons::ide_image(ide, 18.0)))
            .on_hover_text(&tooltip);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &tooltip));
        hover_outline(ui, &resp);
        let popup_id = Popup::default_response_id(&resp);
        // Im Frame des Klicks ist das Popup noch nicht offen (es öffnet
        // weiter unten), die Suche kann aber schon fertig sein
        let opening = resp.clicked() && !Popup::is_id_open(ui.ctx(), popup_id);
        if opening {
            ui.ctx().data_mut(|d| d.remove::<SlnMenu>(popup_id));
            if ide.no_args {
                actions.ide_open = Some((repo.clone(), ide.id.clone(), repo.clone()));
                ui.ctx().data_mut(|d| d.remove::<SlnSearch>(popup_id));
            } else {
                // Solutions beim Öffnen einmal suchen (Worktrees scannt der
                // Repo-Scan nicht) – im Hintergrund: der Ordner kann groß
                // sein oder auf einem langsamen Laufwerk liegen
                let search = SlnSearch::start(ui.ctx(), &repo, profile);
                ui.ctx().data_mut(|d| d.insert_temp(popup_id, search));
            }
        }
        // Ergebnis der Suche übernehmen: ohne Solutions gleich den Ordner
        // öffnen, sonst das Menü füllen
        let search = ui.ctx().data(|d| d.get_temp::<SlnSearch>(popup_id));
        if let Some(solutions) = search.as_ref().and_then(SlnSearch::take) {
            ui.ctx().data_mut(|d| d.remove::<SlnSearch>(popup_id));
            if !opening && !Popup::is_id_open(ui.ctx(), popup_id) {
                // Popup inzwischen weggeklickt: das Ergebnis verfällt, die
                // IDE startet nicht mehr hinterher
            } else if solutions.is_empty() {
                actions.ide_open = Some((repo.clone(), ide.id.clone(), repo.clone()));
                Popup::close_id(ui.ctx(), popup_id);
            } else {
                let menu = SlnMenu::new(solutions, config, &base);
                ui.ctx().data_mut(|d| d.insert_temp(popup_id, menu));
            }
        }
        let searching = ui
            .ctx()
            .data(|d| d.get_temp::<SlnSearch>(popup_id))
            .is_some();
        let menu = ui.ctx().data(|d| d.get_temp::<SlnMenu>(popup_id));
        if !searching && menu.is_none() {
            continue;
        }
        Popup::from_toggle_button_response(&resp)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .align(egui::RectAlign::BOTTOM_END)
            .width(SLN_MENU_WIDTH)
            .show(|ui| {
                let Some(menu) = &menu else {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(tr(lang, "claude_sln_searching"));
                    });
                    return;
                };
                if let Some(file) = sln_menu_ui(ui, menu, config, &base, &repo, actions) {
                    actions.ide_open = Some((repo.clone(), ide.id.clone(), file));
                    ui.close();
                }
            });
    }
}

/// Laufende Solution-Suche einer Menüöffnung (Worker füllt das Ergebnis).
#[derive(Clone)]
struct SlnSearch(std::sync::Arc<std::sync::Mutex<Option<Vec<SolutionFile>>>>);

impl SlnSearch {
    fn start(ctx: &egui::Context, repo: &Path, profile: &crate::config::LanguageProfile) -> Self {
        let search = Self(Default::default());
        let (slot, ctx) = (search.clone(), ctx.clone());
        let (repo, profile) = (repo.to_path_buf(), profile.clone());
        std::thread::spawn(move || {
            let found = scan_solutions_for_repo(&repo, &profile);
            *slot.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(found);
            ctx.request_repaint();
        });
        search
    }

    /// Ergebnis, sobald es da ist (einmalig).
    fn take(&self) -> Option<Vec<SolutionFile>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

const SLN_MENU_WIDTH: f32 = 320.0;

/// Solutions einer Menüöffnung; `preselected` = Index der vorausgewählten.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SlnMenu {
    solutions: Vec<SolutionFile>,
    preselected: usize,
}

impl SlnMenu {
    /// Bevorzugte (Favorit des Repos `base`) zuerst, sonst die auf der
    /// Repo-Karte gewählte, sonst die erste.
    fn new(solutions: Vec<SolutionFile>, config: &AppConfig, base: &Path) -> Self {
        let favorite = config.favorite_solution(base);
        let selected = config
            .get_repo_state(base)
            .and_then(|s| s.selected_solution.as_deref())
            .and_then(|p| p.strip_prefix(base).ok());
        let preselected = preselect_solution(&solutions, favorite, selected);
        Self {
            solutions,
            preselected,
        }
    }
}

/// Index der vorausgewählten Solution: Favorit, sonst `selected` (beide
/// relativ), sonst die erste.
fn preselect_solution(
    solutions: &[SolutionFile],
    favorite: Option<&Path>,
    selected: Option<&Path>,
) -> usize {
    let find = |rel: Option<&Path>| {
        let rel = rel?;
        solutions.iter().position(|s| Path::new(&s.relative) == rel)
    };
    find(favorite).or_else(|| find(selected)).unwrap_or(0)
}

/// Inhalt des Solution-Menüs: je Solution Stern (bevorzugen) und Name,
/// darunter „Nur Ordner“ (`folder`). Liefert die zu öffnende Datei (Enter:
/// die vorausgewählte).
fn sln_menu_ui(
    ui: &mut Ui,
    menu: &SlnMenu,
    config: &AppConfig,
    base: &Path,
    folder: &Path,
    actions: &mut ClaudeSessionActions,
) -> Option<PathBuf> {
    let lang = config.language;
    let favorite = config.favorite_solution(base);
    let mut chosen = None;
    egui::ScrollArea::vertical()
        .max_height(260.0)
        .show(ui, |ui| {
            for (i, sln) in menu.solutions.iter().enumerate() {
                let rel = Path::new(&sln.relative);
                ui.horizontal(|ui| {
                    let is_fav = favorite == Some(rel);
                    let (source, tint, key) = if is_fav {
                        let p = mr_palette(&config.theme, ui.visuals());
                        (ICON_STAR_FILL, p.warn_icon, "claude_sln_fav_remove")
                    } else {
                        (
                            ICON_STAR,
                            ui.visuals().weak_text_color(),
                            "claude_sln_fav_add",
                        )
                    };
                    let star = egui::Image::new(source)
                        .fit_to_exact_size(Vec2::splat(14.0))
                        .tint(tint);
                    let label = tr(lang, key);
                    let star = ui
                        .add(egui::Button::image(star).frame(false))
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    star.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, true, &label)
                    });
                    if star.on_hover_text(&label).clicked() {
                        actions.toggle_favorite_solution =
                            Some((base.to_path_buf(), rel.to_path_buf()));
                    }
                    let label = ui.selectable_label(i == menu.preselected, &sln.relative);
                    if label.clicked() {
                        chosen = Some(sln.path.clone());
                    }
                });
            }
        });
    ui.separator();
    if ui
        .selectable_label(false, RichText::new(tr(lang, "claude_sln_folder")).weak())
        .clicked()
    {
        chosen = Some(folder.to_path_buf());
    }
    if chosen.is_none() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        chosen = menu.solutions.get(menu.preselected).map(|s| s.path.clone());
    }
    chosen
}

/// Offene Session: Klick auf die Kachel fokussiert das Terminal,
/// rechts oben IDE, Shell und Explorer.
fn show_open_card(
    ui: &mut Ui,
    o: &OpenSession,
    config: &AppConfig,
    now_ms: i64,
    preview: Preview,
    actions: &mut ClaudeSessionActions,
) {
    let lang = config.language;
    let stroke = egui::Stroke::new(1.5_f32, status_color(o.live.status));
    let provider = Provider::from_key(&o.live.session_id);
    let tooltip = if crate::claude_live::TERMINAL_FOCUS {
        format!("{}\n{}", tr(lang, "claude_focus_tt"), o.live.cwd)
    } else {
        o.live.cwd.clone()
    };
    let mut star_clicked = false;
    let clicked = clickable_card(
        ui,
        open_card_id(o),
        stroke,
        &tooltip,
        |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    open_buttons(ui, o, config, actions);
                    preview_toggle(ui, &o.live.session_id, preview, lang, actions);
                    ui.add_space(8.0);
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        status_line(ui, o, lang, now_ms);
                        title_row(ui, |ui| {
                            // Stern auch bei offenen Sessions: der Favorit
                            // gilt der Session-ID und bleibt nach dem Schließen
                            star_clicked = favorite_star(ui, &o.live.session_id, config, actions);
                            provider_label(ui, provider);
                            ui.add(
                                egui::Label::new(RichText::new(&o.title).size(13.0).strong())
                                    .truncate(),
                            );
                        });
                        if let Some(prompt) = &o.last_prompt {
                            ui.add(
                                egui::Label::new(RichText::new(prompt).size(11.5).weak())
                                    .truncate(),
                            );
                        }
                        footer(
                            ui,
                            &o.place,
                            config.ai_full_paths.then(|| o.work_dir()),
                            o.branch.as_deref(),
                            None,
                        );
                    });
                });
            });
        },
        |ui| show_preview(ui, preview, lang, provider),
    );
    if clicked && !star_clicked && actions.toggle_preview.is_none() {
        // Ohne Fensterfokus öffnet der Klick wenigstens die Vorschau.
        if !crate::claude_live::TERMINAL_FOCUS {
            actions.toggle_preview = Some(o.live.session_id.clone());
            return;
        }
        actions.focus_session(&o.live);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude_live::{LiveSession, TERMINAL_FOCUS};
    use crate::claude_sessions::AiSession;
    use crate::i18n::{tr, Language};
    use std::path::PathBuf;

    fn session(id: &str, title: &str) -> AiSession {
        AiSession {
            rollout: None,
            id: id.to_string(),
            cwd: format!("C:\\{id}"),
            title: title.to_string(),
            last_prompt: None,
            git_branch: None,
            last_activity: 1,
            work_dirs: Vec::new(),
        }
    }

    fn de_config() -> AppConfig {
        AppConfig {
            language: Language::De,
            ..AppConfig::default()
        }
    }

    fn entry(id: &str, title: &str) -> SessionEntry {
        SessionEntry {
            session: session(id, title),
            repo_path: PathBuf::from("C:\\repo"),
            repo_name: "repo".to_string(),
            is_worktree: false,
        }
    }

    fn open(pid: u32, id: &str, title: &str, status: LiveStatus) -> OpenSession {
        OpenSession {
            live: LiveSession {
                pid,
                session_id: id.to_string(),
                cwd: format!("C:\\{id}"),
                status,
                status_since_ms: 0,
                name: None,
                proc_start: None,
            },
            title: title.to_string(),
            place: "repo".to_string(),
            repo_path: None,
            profile_path: None,
            dirty: None,
            branch: None,
            last_prompt: None,
        }
    }

    #[test]
    fn visible_lists_excludes_open_and_applies_search() {
        let open_list = [
            open(1, "a1", "Login fixen", LiveStatus::Busy),
            open(2, "x", "Doku", LiveStatus::Idle),
        ];
        let entries = [
            entry("a1", "Login fixen"),
            entry("b1", "Login Review"),
            entry("c1", "Refactoring"),
        ];

        let (o, rest) = visible_lists(&open_list, &entries, "", &[]);
        assert_eq!(o.len(), 2);
        let ids: Vec<&str> = rest.iter().map(|e| e.session.id.as_str()).collect();
        assert_eq!(ids, ["b1", "c1"], "offene Session nicht doppelt");

        let (o, rest) = visible_lists(&open_list, &entries, "login", &[]);
        assert_eq!(o.len(), 1);
        let ids: Vec<&str> = rest.iter().map(|e| e.session.id.as_str()).collect();
        assert_eq!(ids, ["b1"]);
    }

    #[test]
    fn mixed_provider_filters_respect_favorites_and_open_ids() {
        let open_list = [open(1, "same", "Task", LiveStatus::Busy)];
        let entries = [
            entry("same", "Task"),
            entry("codex:same", "Task"),
            entry("codex:other", "Other"),
        ];
        let favs = ["codex:same".to_string()];
        let (mut live, mut history) = visible_lists(&open_list, &entries, "", &favs);
        let filters = SessionFilters {
            provider: Some(Provider::Codex),
            favorites_only: true,
        };
        filters.apply(&mut live, &mut history, &favs);
        assert!(live.is_empty());
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].session.id, "codex:same");
        let (live, history) = visible_lists(&open_list, &entries, "claude task", &favs);
        assert_eq!(live.len(), 1);
        assert!(history.is_empty());
    }

    #[test]
    fn visible_lists_favorites_first() {
        let open_list = [open(1, "f-open", "Offen", LiveStatus::Busy)];
        let mut old = entry("f-old", "Alt");
        old.session.last_activity = 1;
        let mut new1 = entry("n1", "Neu1");
        new1.session.last_activity = 50;
        let mut new2 = entry("n2", "Neu2");
        new2.session.last_activity = 40;
        let mut fopen = entry("f-open", "Offen");
        fopen.session.last_activity = 60;
        let entries = [new1, new2, old, fopen];
        let favs = ["f-old".to_string(), "f-open".to_string()];
        let (o, rest) = visible_lists(&open_list, &entries, "", &favs);
        assert_eq!(o.len(), 1);
        let ids: Vec<&str> = rest.iter().map(|e| e.session.id.as_str()).collect();
        assert_eq!(
            ids,
            ["f-old", "n1", "n2"],
            "offener Favorit nur in Open-Liste"
        );
    }

    /// Rendert `draw` mehrmals; `pointer` = Mauszeiger relativ zur Karte `id`.
    fn run_ui(
        id: egui::Id,
        pointer: impl Fn(egui::Rect) -> egui::Pos2,
        click: bool,
        mut draw: impl FnMut(&mut Ui, &mut ClaudeSessionActions),
    ) -> (egui::Context, ClaudeSessionActions) {
        let ctx = egui::Context::default();
        // Echte Icon-Größen (SVG), sonst sind Icon-Buttons zu schmal
        egui_extras::install_image_loaders(&ctx);
        let mut actions = ClaudeSessionActions::default();
        let mut rect: Option<egui::Rect> = None;
        for frame in 0..4 {
            let mut raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 400.0),
                )),
                ..egui::RawInput::default()
            };
            if let Some(pos) = rect.map(&pointer) {
                raw.events.push(egui::Event::PointerMoved(pos));
                if click && frame == 3 {
                    for pressed in [true, false] {
                        raw.events.push(egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        });
                    }
                }
            }
            let output = ctx.run_ui(raw, |ui| draw(ui, &mut actions));
            output.drop_without_applying_deltas();
            rect = ctx.read_response(id).map(|r| r.rect);
        }
        (ctx, actions)
    }

    fn on_button(r: egui::Rect) -> egui::Pos2 {
        egui::pos2(r.right() - 40.0, r.center().y)
    }

    fn on_body(r: egui::Rect) -> egui::Pos2 {
        egui::pos2(r.left() + 60.0, r.center().y)
    }

    #[test]
    fn resume_button_sits_above_card_click_area() {
        let e = entry("a1", "Titel");
        let draw = |ui: &mut Ui, a: &mut ClaudeSessionActions| {
            show_session_card(ui, &e, &de_config(), 10, Preview::Collapsed, a);
        };
        let (ctx, _) = run_ui(card_id(&e), on_button, false, draw);
        let card = ctx.read_response(card_id(&e)).expect("Karte");
        assert!(!card.hovered(), "Karte verdeckt den Button");

        let (_, actions) = run_ui(card_id(&e), on_button, true, draw);
        assert_eq!(actions.resume, Some(e.clone()));
    }

    /// Zeichnet `draw` mit AccessKit; klickt im 4. Frame auf das Element mit
    /// dem Label `needle`. Liefert Aktionen und alle Labels des letzten Frames.
    fn click_label(
        needle: &str,
        draw: impl FnMut(&mut Ui, &mut ClaudeSessionActions),
    ) -> (ClaudeSessionActions, Vec<String>) {
        click_label_until(needle, draw, |_, _| true)
    }

    /// Wie `click_label`; zeichnet nach dem Klick weiter, bis `done` gilt
    /// (Ergebnis eines Hintergrund-Threads, höchstens 5 s).
    fn click_label_until(
        needle: &str,
        mut draw: impl FnMut(&mut Ui, &mut ClaudeSessionActions),
        done: impl Fn(&ClaudeSessionActions, &[String]) -> bool,
    ) -> (ClaudeSessionActions, Vec<String>) {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        egui_extras::install_image_loaders(&ctx);
        let mut target = None;
        let mut actions = ClaudeSessionActions::default();
        let mut labels = Vec::new();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        for frame in 0.. {
            if frame > 3 {
                if done(&actions, &labels) {
                    break;
                }
                assert!(std::time::Instant::now() < until, "{labels:?}");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            let mut raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 400.0),
                )),
                ..egui::RawInput::default()
            };
            if let (Some(pos), 3) = (target, frame) {
                raw.events.push(egui::Event::PointerMoved(pos));
                for pressed in [true, false] {
                    raw.events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
            }
            let output = ctx.run_ui(raw, |ui| draw(ui, &mut actions));
            target = find_label(&output, needle);
            labels = output
                .platform_output
                .accesskit_update
                .iter()
                .flat_map(|u| u.nodes.iter())
                .filter_map(|(_, n)| n.label().or(n.value()).map(str::to_string))
                .collect();
            output.drop_without_applying_deltas();
        }
        (actions, labels)
    }

    #[test]
    fn full_paths_toggle_and_card_locations_cover_history_and_open_sessions() {
        let mut config = de_config();
        let mut current = open(0, "codex:thread", "Offen", LiveStatus::Idle);
        current.repo_path = Some(PathBuf::from(r"C:\worktrees\repo"));
        let history = entry("previous", "Verlauf");
        let draw = |config: &AppConfig| {
            let data = ViewData {
                open: std::slice::from_ref(&current),
                entries: std::slice::from_ref(&history),
                scanning: false,
                config,
                now_ms: 10_000,
                expanded: &HashSet::new(),
                previews: &HashMap::new(),
            };
            click_label("Vollständige Pfade", |ui, a| {
                show_claude_sessions(
                    ui,
                    &data,
                    &mut String::new(),
                    &mut SessionFilters::default(),
                    a,
                );
            })
        };
        let (actions, short) = draw(&config);
        assert_eq!(actions.full_paths, Some(true));
        assert_eq!(short.iter().filter(|l| *l == "repo").count(), 2);
        config.ai_full_paths = true;
        let (actions, full) = draw(&config);
        assert_eq!(actions.full_paths, Some(false));
        assert!(full.iter().any(|l| l == r"C:\worktrees\repo"), "{full:?}");
        assert!(full.iter().any(|l| l == r"C:\repo"));
        current.repo_path = None;
        let (_, outside) = click_label("", |ui, a| {
            show_open_card(ui, &current, &config, 0, Preview::Collapsed, a);
        });
        assert!(outside.contains(&current.live.cwd));
    }

    #[test]
    fn long_paths_wrap_within_the_card() {
        let short = open(1, "a", "Kurz", LiveStatus::Idle);
        let mut long = open(2, "b", "Lang", LiveStatus::Idle);
        long.repo_path = Some(PathBuf::from("a".repeat(500)));
        let config = AppConfig {
            ai_full_paths: true,
            ..Default::default()
        };
        let (ctx, _) = run_ui(open_card_id(&short), on_body, false, |ui, a| {
            show_open_card(ui, &short, &config, 0, Preview::Collapsed, a);
            show_open_card(ui, &long, &config, 0, Preview::Collapsed, a);
        });
        let rect = |o: &OpenSession| ctx.read_response(open_card_id(o)).unwrap().rect;
        assert_eq!(rect(&short).width(), rect(&long).width());
        assert!(rect(&short).height() < rect(&long).height());
    }

    #[test]
    fn star_click_toggles_favorite_without_resume() {
        let e = entry("a1", "Titel");
        let config = AppConfig::default();
        let label = tr(config.language, "repo_fav_add");
        let (actions, _) = click_label(&label, |ui, a| {
            show_session_card(ui, &e, &config, 10, Preview::Collapsed, a);
        });
        assert_eq!(actions.toggle_favorite.as_deref(), Some("a1"));
        assert_eq!(actions.resume, None);
    }

    #[test]
    fn open_card_star_marks_favorite_without_focusing() {
        // Offene Sessions lassen sich auch als Favorit markieren; der Favorit
        // hängt an der Session-ID und bleibt nach dem Schließen
        let o = open(3, "a1", "Titel", LiveStatus::Idle);
        let config = AppConfig::default();
        let add = tr(config.language, "repo_fav_add");
        let (actions, labels) = click_label(&add, |ui, a| {
            show_open_card(ui, &o, &config, 0, Preview::Collapsed, a);
        });
        assert!(labels.contains(&add), "{labels:?}");
        assert_eq!(actions.toggle_favorite.as_deref(), Some("a1"));
        assert_eq!(actions.focus, None);
    }

    #[test]
    fn open_card_shows_filled_star_for_favorite() {
        let o = open(3, "a1", "Titel", LiveStatus::Idle);
        let mut config = AppConfig::default();
        config.toggle_favorite_session("a1");
        let remove = tr(config.language, "repo_fav_remove");
        let add = tr(config.language, "repo_fav_add");
        let (actions, labels) = click_label(&remove, |ui, a| {
            show_open_card(ui, &o, &config, 0, Preview::Collapsed, a);
        });
        assert!(labels.contains(&remove), "{labels:?}");
        assert!(!labels.contains(&add), "{labels:?}");
        assert_eq!(actions.toggle_favorite.as_deref(), Some("a1"));
        assert_eq!(actions.focus, None);
    }

    #[test]
    fn click_on_card_body_resumes() {
        let e = entry("a1", "Titel");
        let (_, actions) = run_ui(card_id(&e), on_body, true, |ui, a| {
            show_session_card(ui, &e, &de_config(), 10, Preview::Collapsed, a);
        });
        assert_eq!(actions.resume, Some(e.clone()));
        assert_eq!(actions.focus, None);
    }

    #[test]
    fn click_on_card_title_opens_preview() {
        let e = entry("codex:a1", "Ein recht langer Titel");
        let (actions, labels) = click_label(&e.session.title, |ui, a| {
            show_session_card(ui, &e, &de_config(), 10, Preview::Collapsed, a);
        });
        assert!(labels.iter().any(|l| l == "Codex"));
        assert_eq!(actions.toggle_preview.as_deref(), Some("codex:a1"));
        assert_eq!(actions.resume, None);
    }

    #[test]
    fn codex_live_card_filters_and_requests_focus_by_session_id() {
        let o = open(0, "codex:a", "Login", LiveStatus::Busy);
        let live = [o.clone()];
        let history = [entry("codex:a", "Login")];
        let (mut current, mut rest) = visible_lists(&live, &history, "codex login", &[]);
        let filters = SessionFilters {
            provider: Some(Provider::Codex),
            favorites_only: false,
        };
        filters.apply(&mut current, &mut rest, &[]);
        assert_eq!(current.len(), 1);
        assert!(rest.is_empty());
        let (_, actions) = run_ui(open_card_id(&o), on_body, true, |ui, a| {
            show_open_card(ui, &o, &de_config(), 0, Preview::Collapsed, a);
        });
        assert_eq!(actions.focus, None);
        assert_eq!(actions.resume, None);
        if TERMINAL_FOCUS {
            assert_eq!(actions.toggle_preview, None);
            assert_eq!(actions.focus_codex.as_deref(), Some("codex:a"));
        } else {
            assert_eq!(actions.toggle_preview.as_deref(), Some("codex:a"));
            assert_eq!(actions.focus_codex, None);
        }
    }

    #[test]
    fn open_title_focuses_terminal_and_arrow_only_previews() {
        let o = open(4016, "a1", "Login reparieren", LiveStatus::Idle);
        let config = de_config();
        let draw = |ui: &mut Ui, a: &mut ClaudeSessionActions| {
            show_open_card(ui, &o, &config, 0, Preview::Collapsed, a)
        };
        let (actions, labels) = click_label(&o.title, draw);
        assert_eq!(actions.focus, TERMINAL_FOCUS.then_some(4016));
        assert_eq!(
            actions.toggle_preview.as_deref(),
            (!TERMINAL_FOCUS).then_some("a1")
        );
        assert!(!labels
            .iter()
            .any(|label| label == "Anzeigen" || label == "Show"));
        let (actions, _) = click_label(&tr(config.language, "claude_preview_show"), draw);
        assert_eq!(actions.toggle_preview.as_deref(), Some("a1"));
        assert_eq!(actions.focus, None);
    }

    #[test]
    fn status_line_shows_git_changes_only_when_known() {
        for (id, status) in [("a", LiveStatus::Idle), ("codex:b", LiveStatus::Busy)] {
            let mut session = open(1, id, "Titel", status);
            for dirty in [None, Some(true), Some(false)] {
                session.dirty = dirty;
                let (_, labels) = click_label("Titel", |ui, actions| {
                    show_open_card(ui, &session, &de_config(), 0, Preview::Collapsed, actions)
                });
                assert_eq!(
                    labels.iter().any(|label| label == "Offene Änderungen"),
                    dirty == Some(true)
                );
                assert_eq!(
                    labels.iter().any(|label| label == "Keine Änderungen"),
                    dirty == Some(false)
                );
            }
        }
    }

    #[test]
    fn click_on_open_card_focuses_terminal() {
        for status in [
            LiveStatus::Busy,
            LiveStatus::Shell,
            LiveStatus::Waiting,
            LiveStatus::Idle,
        ] {
            let o = open(4016, "a1", "Titel", status);
            let (_, actions) = run_ui(open_card_id(&o), on_body, true, |ui, a| {
                show_open_card(
                    ui,
                    &o,
                    &crate::config::AppConfig::default(),
                    5_000,
                    Preview::Collapsed,
                    a,
                );
            });
            assert_eq!(actions.focus, TERMINAL_FOCUS.then_some(4016), "{status:?}");
            assert_eq!(actions.resume, None);
        }
    }

    #[test]
    fn open_cards_have_equal_full_width() {
        let short = open(1, "a", "Kurz", LiveStatus::Idle);
        let mut long = open(2, "b", "Lang", LiveStatus::Busy);
        long.last_prompt = Some("x ".repeat(30));
        let config = crate::config::AppConfig::default();
        let (ctx, _) = run_ui(open_card_id(&short), on_body, false, |ui, a| {
            show_open_card(ui, &short, &config, 0, Preview::Collapsed, a);
            show_open_card(ui, &long, &config, 0, Preview::Collapsed, a);
        });
        let w = |o: &OpenSession| ctx.read_response(open_card_id(o)).unwrap().rect.width();
        assert_eq!(w(&short), w(&long));
        assert!(w(&short) > 750.0, "volle Breite: {}", w(&short));
    }

    #[test]
    fn explorer_button_on_open_card_does_not_focus() {
        let o = open(7, "a1", "Titel", LiveStatus::Busy);
        let config = crate::config::AppConfig::default();
        // Explorer-Button: ganz rechts in der ersten Zeile
        let on_explorer = |r: egui::Rect| egui::pos2(r.right() - 25.0, r.top() + 23.0);
        let (_, actions) = run_ui(open_card_id(&o), on_explorer, true, |ui, a| {
            show_open_card(ui, &o, &config, 0, Preview::Collapsed, a);
        });
        assert_eq!(actions.explorer_open, Some(PathBuf::from("C:\\a1")));
        assert_eq!(actions.focus, None);
    }

    fn sln(rel: &str) -> SolutionFile {
        SolutionFile {
            path: PathBuf::from("/r").join(rel),
            relative: rel.to_string(),
        }
    }

    #[test]
    fn preselect_prefers_favorite_then_card_choice_then_first() {
        let list = [sln("a.sln"), sln("sub/b.sln"), sln("c.sln")];
        let b = Path::new("sub/b.sln");
        let c = Path::new("c.sln");
        assert_eq!(preselect_solution(&list, Some(b), Some(c)), 1);
        assert_eq!(preselect_solution(&list, None, Some(c)), 2);
        // Favorit nicht (mehr) vorhanden: nächste Stufe
        let gone = Path::new("weg.sln");
        assert_eq!(preselect_solution(&list, Some(gone), Some(c)), 2);
        assert_eq!(preselect_solution(&list, Some(gone), None), 0);
    }

    #[test]
    fn sln_menu_uses_favorite_of_base_repo() {
        let mut config = AppConfig::default();
        let base = Path::new("/r");
        config.get_repo_state_mut(base).selected_solution = Some(PathBuf::from("/r/a.sln"));
        let list = vec![sln("a.sln"), sln("sub/b.sln")];
        assert_eq!(SlnMenu::new(list.clone(), &config, base).preselected, 0);
        config.toggle_favorite_solution(base, Path::new("sub/b.sln"));
        assert_eq!(SlnMenu::new(list, &config, base).preselected, 1);
    }

    fn ide_tooltip(config: &AppConfig) -> (String, String) {
        let ide = &config.get_active_profile().visible_ides()[0];
        let tooltip = format!("{} {}", tr(config.language, "open_in"), ide.display_name);
        (tooltip, ide.id.clone())
    }

    #[test]
    fn ide_button_opens_solution_menu_instead_of_ide() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.sln"), "").unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub").join("b.sln"), "").unwrap();
        let mut o = open(3, "a1", "Titel", LiveStatus::Idle);
        o.repo_path = Some(dir.path().to_path_buf());
        let config = AppConfig::default();
        let (tooltip, _) = ide_tooltip(&config);
        // Die Solutions sucht ein Hintergrund-Thread: bis das Menü steht
        let (actions, labels) = click_label_until(
            &tooltip,
            |ui, a| show_open_card(ui, &o, &config, 0, Preview::Collapsed, a),
            |_, labels| labels.iter().any(|l| l == "a.sln"),
        );
        assert_eq!(actions.ide_open, None, "erst wählen");
        assert_eq!(actions.focus, None);
        let b = PathBuf::from("sub").join("b.sln").display().to_string();
        assert!(labels.contains(&"a.sln".to_string()), "{labels:?}");
        assert!(labels.contains(&b), "{labels:?}");
    }

    #[test]
    fn ide_button_without_solutions_opens_folder() {
        let dir = tempfile::tempdir().unwrap();
        let mut o = open(3, "a1", "Titel", LiveStatus::Idle);
        o.repo_path = Some(dir.path().to_path_buf());
        let config = AppConfig::default();
        let (tooltip, ide_id) = ide_tooltip(&config);
        let (actions, _) = click_label_until(
            &tooltip,
            |ui, a| show_open_card(ui, &o, &config, 0, Preview::Collapsed, a),
            |actions, _| actions.ide_open.is_some(),
        );
        let repo = dir.path().to_path_buf();
        assert_eq!(actions.ide_open, Some((repo.clone(), ide_id, repo)));
    }

    #[test]
    fn sln_menu_click_opens_file_and_star_marks_favorite() {
        let config = AppConfig::default();
        let menu = SlnMenu {
            solutions: vec![sln("a.sln"), sln("b.sln")],
            preselected: 0,
        };
        let base = Path::new("/r");
        let folder = Path::new("/r/wt");
        let pick = |needle: &str| {
            let mut chosen = None;
            let (actions, _) = click_label(needle, |ui, a| {
                if let Some(f) = sln_menu_ui(ui, &menu, &config, base, folder, a) {
                    chosen = Some(f);
                }
            });
            (chosen, actions)
        };
        assert_eq!(pick("b.sln").0, Some(PathBuf::from("/r/b.sln")));
        let (chosen, actions) = pick(&tr(config.language, "claude_sln_fav_add"));
        assert_eq!(chosen, None);
        assert_eq!(
            actions.toggle_favorite_solution,
            Some((base.to_path_buf(), PathBuf::from("a.sln")))
        );
        let folder_only = tr(config.language, "claude_sln_folder");
        assert_eq!(pick(&folder_only).0, Some(folder.to_path_buf()));
    }

    #[test]
    fn card_id_differs_for_same_session_in_two_folders() {
        let a = entry("x", "T");
        let mut b = a.clone();
        b.session.cwd = "C:\\anders".to_string();
        assert_ne!(card_id(&a), card_id(&b));
    }

    /// Knoten-Mitte per AccessKit-Label (Teilstring).
    fn find_label(output: &egui::FullOutput, needle: &str) -> Option<egui::Pos2> {
        let update = output.platform_output.accesskit_update.as_ref()?;
        update
            .nodes
            .iter()
            .find(|(_, n)| n.label().or(n.value()).is_some_and(|l| l.contains(needle)))
            .and_then(|(_, n)| n.bounds())
            .map(|b| egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
    }

    #[test]
    fn preview_toggle_click_toggles_without_resuming() {
        let e = entry("a1", "Titel");
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        egui_extras::install_image_loaders(&ctx);
        let mut target = None;
        let mut actions = ClaudeSessionActions::default();
        for frame in 0..4 {
            let mut raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 400.0),
                )),
                ..egui::RawInput::default()
            };
            if let (Some(pos), 3) = (target, frame) {
                raw.events.push(egui::Event::PointerMoved(pos));
                for pressed in [true, false] {
                    raw.events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
            }
            let output = ctx.run_ui(raw, |ui| {
                show_session_card(ui, &e, &de_config(), 10, Preview::Collapsed, &mut actions);
            });
            target = find_label(&output, "Letzte Nachrichten zeigen");
            output.drop_without_applying_deltas();
        }
        assert_eq!(actions.toggle_preview.as_deref(), Some("a1"));
        assert_eq!(actions.resume, None);
    }

    #[test]
    fn expanded_preview_shows_messages_and_spinner_while_loading() {
        let o = open(3, "a1", "Titel", LiveStatus::Idle);
        let config = crate::config::AppConfig::default();
        let items = vec![
            PreviewItem {
                role: PreviewRole::User,
                text: "Fix den Login".into(),
            },
            PreviewItem {
                role: PreviewRole::Tool,
                text: "Edit src/login.rs".into(),
            },
        ];
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut a = ClaudeSessionActions::default();
        // (gefunden, Höhe der gezeichneten Karte, Höhe der Klickfläche)
        let mut height = |preview: Preview| {
            let mut card = 0.0;
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                card = ui
                    .scope(|ui| show_open_card(ui, &o, &config, 0, preview, &mut a))
                    .response
                    .rect
                    .height();
            });
            let found = (
                find_label(&output, "Fix den Login").is_some(),
                find_label(&output, "→ Edit src/login.rs").is_some(),
            );
            output.drop_without_applying_deltas();
            let click = ctx
                .data(|d| d.get_temp::<egui::Rect>(open_card_id(&o).with("rect")))
                .map_or(0.0, |r| r.height());
            (found, card, click)
        };
        height(Preview::Collapsed);
        let (found, collapsed, click_collapsed) = height(Preview::Collapsed);
        assert_eq!(found, (false, false));
        height(Preview::Expanded(Some(&items)));
        let (found, expanded, click_expanded) = height(Preview::Expanded(Some(&items)));
        assert_eq!(found, (true, true));
        assert!(expanded > collapsed + 20.0, "{collapsed} → {expanded}");
        assert!(
            click_expanded <= click_collapsed + 4.0,
            "Klick in die Vorschau zählt nicht als Kartenklick: \
             {click_collapsed} → {click_expanded}"
        );
        height(Preview::Expanded(None));
        let (_, loading, _) = height(Preview::Expanded(None));
        assert!(loading > collapsed, "Spinner braucht Platz");
    }

    #[test]
    fn claude_keys_translated() {
        for key in [
            "view_claude",
            "view_claude_tt",
            "ai_all",
            "ai_favorites",
            "ai_full_paths",
            "ai_filtered_empty",
            "ai_history_hint",
            "codex_open",
            "codex_busy",
            "claude_search_hint",
            "claude_none_found",
            "claude_none_hint",
            "claude_no_matches",
            "claude_resume",
            "claude_resume_tt",
            "claude_scanning",
            "claude_status",
            "claude_open_section",
            "claude_all_section",
            "claude_st_waiting",
            "claude_st_idle",
            "claude_st_shell",
            "claude_focus_tt",
            "claude_focus_failed",
            "claude_waiting_tt",
        ] {
            for lang in [Language::De, Language::En] {
                assert_ne!(tr(lang, key), key, "{key} fehlt für {lang:?}");
            }
        }
    }

    #[test]
    fn cards_outside_viewport_are_not_built() {
        let entries: Vec<SessionEntry> = (0..60)
            .map(|i| entry(&format!("s{i}"), &format!("Titel {i}")))
            .collect();
        let config = AppConfig::default();
        let expanded = HashSet::new();
        let previews = HashMap::new();
        let data = ViewData {
            open: &[],
            entries: &entries,
            scanning: false,
            config: &config,
            now_ms: 10_000,
            expanded: &expanded,
            previews: &previews,
        };
        let mut search = String::new();
        let first = card_id(&entries[0]);
        let last = card_id(&entries[59]);
        let (ctx, _) = run_ui(first, on_body, false, |ui, a| {
            show_claude_sessions(ui, &data, &mut search, &mut SessionFilters::default(), a);
        });
        assert!(ctx.read_response(first).is_some(), "sichtbare Karte fehlt");
        assert!(
            ctx.read_response(last).is_none(),
            "Karte außerhalb des Sichtbereichs wurde aufgebaut"
        );
    }
}
