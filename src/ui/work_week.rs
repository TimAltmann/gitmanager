//! Arbeitswoche: Wochenstreifen, Tagesjournal und weitere Zeiten für das gewählte Ticket.
use crate::claude_live::{LiveSession, TERMINAL_FOCUS};
use crate::claude_sessions::{Provider, SessionEntry};
use crate::config::AppConfig;
use crate::i18n::{count_text, tr, tr_fmt, Language};
use crate::ui::claude_sessions::ClaudeSessionActions;
use crate::ui::icons::{ICON_CHEVRON_DOWN, ICON_GIT_BRANCH};
use crate::ui::theme::{mr_palette, MrPalette};
use crate::ui::widgets::icon_image;
use crate::work_week::{Entry, Journal};
use chrono::{Datelike, Days, NaiveDate, Timelike};
use egui::{
    pos2, vec2, Align2, Color32, FontId, Rect, RichText, Role, Sense, Stroke, Ui, WidgetInfo,
};
use std::collections::{HashMap, HashSet};

pub enum SessionTarget<'a> {
    Resume(&'a SessionEntry),
    Open(&'a LiveSession),
}

impl SessionTarget<'_> {
    fn button(
        self,
        ui: &mut Ui,
        lang: Language,
        terminal_focus: bool,
        actions: &mut ClaudeSessionActions,
    ) {
        match self {
            Self::Resume(entry) => {
                let session = &entry.session;
                let provider = Provider::from_key(&session.id);
                if ui
                    .button(tr(lang, "claude_resume"))
                    .on_hover_text(tr_fmt(
                        lang,
                        "claude_resume_tt",
                        &[session.resume_dir(), provider.label()],
                    ))
                    .clicked()
                {
                    actions.resume = Some(entry.clone());
                }
            }
            Self::Open(live) if terminal_focus => {
                // Wechselt die Aktion während des Klicks, darf das Loslassen
                // weder „Fortsetzen“ noch ein anderes Terminal auslösen.
                ui.push_id(("terminal", live.pid), |ui| {
                    if ui
                        .button(tr(lang, "week_focus"))
                        .on_hover_text(tr(lang, "claude_focus_tt"))
                        .clicked()
                    {
                        actions.focus_session(live);
                    }
                });
            }
            Self::Open(_) => {
                ui.weak(tr(lang, "codex_open"));
            }
        }
    }
}

pub struct View {
    journal: Journal,
    selected: NaiveDate,
    weekend: bool,
    session: Option<String>,
    expanded: HashSet<String>,
}

fn weekday(day: NaiveDate, lang: Language) -> &'static str {
    let names = match lang {
        Language::De => [
            "Montag",
            "Dienstag",
            "Mittwoch",
            "Donnerstag",
            "Freitag",
            "Samstag",
            "Sonntag",
        ],
        Language::En => [
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
            "Sunday",
        ],
    };
    names[day.weekday().num_days_from_monday() as usize]
}

fn month(day: NaiveDate, lang: Language) -> &'static str {
    let names = match lang {
        Language::De => [
            "Januar",
            "Februar",
            "März",
            "April",
            "Mai",
            "Juni",
            "Juli",
            "August",
            "September",
            "Oktober",
            "November",
            "Dezember",
        ],
        Language::En => [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ],
    };
    names[day.month0() as usize]
}

fn date(day: NaiveDate, lang: Language) -> String {
    match lang {
        Language::De => format!("{}. {} {}", day.day(), month(day, lang), day.year()),
        Language::En => format!("{} {}, {}", month(day, lang), day.day(), day.year()),
    }
}

fn week_range(start: NaiveDate, lang: Language) -> String {
    let end = start + Days::new(6);
    if start.month() != end.month() {
        return format!("{} – {}", date(start, lang), date(end, lang));
    }
    match lang {
        Language::De => format!("{}. – {}", start.day(), date(end, lang)),
        Language::En => format!(
            "{} {}–{}, {}",
            month(start, lang),
            start.day(),
            end.day(),
            end.year()
        ),
    }
}

fn count(lang: Language, n: usize) -> String {
    count_text(lang, n, "week_one_session", "week_sessions")
}

/// Kurzname des Wochentags (zwei Zeichen, nicht Bytes).
fn weekday_short(day: NaiveDate, lang: Language) -> String {
    weekday(day, lang).chars().take(2).collect()
}

/// Der Tagesindex ist nach Beginn sortiert. Die erste Session bestimmt
/// die Position des Tickets, Einträge ohne Ticket stehen immer für sich.
fn groups(entries: &[Entry]) -> Vec<Vec<&Entry>> {
    let mut groups = Vec::new();
    let mut indices = HashMap::new();
    for entry in entries {
        let next = groups.len();
        let index = match entry.ticket.as_deref() {
            Some(ticket) => *indices.entry(ticket).or_insert(next),
            None => next,
        };
        if index == next {
            groups.push(Vec::new());
        }
        groups[index].push(entry);
    }
    groups
}

/// Vereinigung der Zeitspannen, damit parallele Sessions nur einmal zählen.
fn total(group: &[&Entry]) -> chrono::Duration {
    let mut end = group[0].start;
    let mut duration = chrono::Duration::zero();
    for entry in group {
        if entry.end > end {
            duration += entry.end - entry.start.max(end);
            end = entry.end;
        }
    }
    duration
}

fn duration_text(duration: chrono::Duration) -> String {
    let minutes = duration.num_minutes();
    match minutes {
        0 if !duration.is_zero() => "< 1 min".into(),
        0..60 => format!("{minutes} min"),
        _ => format!("{} h {:02} min", minutes / 60, minutes % 60),
    }
}

fn color(entry: &Entry, p: &MrPalette) -> Color32 {
    let Some(ticket) = &entry.ticket else {
        return p.text2;
    };
    let colors = [
        p.run_text,
        p.ok_text,
        p.warn_text,
        p.fail_text,
        p.reviewer_text,
    ];
    let key = ticket
        .bytes()
        .fold(0usize, |v, b| v.wrapping_mul(31).wrapping_add(b as usize));
    colors[key % colors.len()]
}

impl View {
    pub fn new(journal: Journal) -> Self {
        let selected = journal.today;
        Self {
            journal,
            selected,
            weekend: selected.weekday().num_days_from_monday() >= 5,
            session: None,
            expanded: HashSet::new(),
        }
    }

    pub fn update(&mut self, journal: Journal) {
        if self.selected == self.journal.today && journal.today != self.selected {
            self.select(journal.today);
        }
        self.journal = journal;
    }

    fn select(&mut self, day: NaiveDate) {
        if day != self.selected {
            self.expanded.clear();
        }
        self.selected = day;
        self.weekend |= day.weekday().num_days_from_monday() >= 5;
        self.session = None;
    }

    fn monday(&self) -> NaiveDate {
        self.selected - Days::new(self.selected.weekday().num_days_from_monday() as u64)
    }

    fn dates(&self) -> impl Iterator<Item = NaiveDate> + use<> {
        let monday = self.monday();
        (0..if self.weekend { 7 } else { 5 }).map(move |d| monday + Days::new(d))
    }

    fn entries(&self, day: NaiveDate) -> &[Entry] {
        self.journal.days.get(&day).map_or(&[], Vec::as_slice)
    }

    pub fn status(&self, lang: Language) -> String {
        let mut tickets = HashSet::new();
        let mut sessions = HashSet::new();
        for day in self.dates() {
            for entry in self.entries(day) {
                sessions.insert(&entry.id);
                if let Some(ticket) = &entry.ticket {
                    tickets.insert(ticket);
                }
            }
        }
        tr_fmt(
            lang,
            "week_status",
            &[
                &count_text(lang, tickets.len(), "week_one_ticket", "week_tickets"),
                &count(lang, sessions.len()),
            ],
        )
    }

    fn navigation(&mut self, ui: &mut Ui, lang: Language, loading: bool) {
        ui.horizontal(|ui| {
            for (prev, key) in [(true, "week_prev"), (false, "week_next")] {
                let angle = if prev { 1.0 } else { -1.0 } * std::f32::consts::FRAC_PI_2;
                let image = icon_image(ICON_CHEVRON_DOWN, 14., ui.visuals().text_color())
                    .rotate(angle, vec2(0.5, 0.5));
                let label = tr(lang, key);
                let resp = ui.add(egui::Button::image(image).min_size(vec2(28., 26.)));
                resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
                if resp.on_hover_text(label).clicked() {
                    let delta = if prev { -7 } else { 7 };
                    self.select(self.selected + chrono::Duration::days(delta));
                }
            }
            ui.weak(tr_fmt(
                lang,
                "week_number",
                &[&self.selected.iso_week().week().to_string()],
            ));
            ui.label(
                RichText::new(week_range(self.monday(), lang))
                    .size(17.)
                    .strong(),
            );
            if ui.button(tr(lang, "week_now")).clicked() {
                self.select(self.journal.today);
            }
            if loading {
                ui.spinner();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .checkbox(&mut self.weekend, tr(lang, "week_weekend"))
                    .changed()
                    && !self.weekend
                    && self.selected.weekday().num_days_from_monday() >= 5
                {
                    self.select(self.monday() + Days::new(4));
                }
            });
        });
    }

    pub fn show<'a>(
        &mut self,
        ui: &mut Ui,
        config: &AppConfig,
        loading: bool,
        resolve: impl Fn(&str) -> Option<SessionTarget<'a>>,
    ) -> ClaudeSessionActions {
        let mut actions = ClaudeSessionActions::default();
        let lang = config.language;
        let p = mr_palette(&config.theme, ui.visuals());
        self.navigation(ui, lang, loading);
        ui.add_space(10.);
        // Gemeinsamer Maßstab, der auch frühe oder späte Sessions einschließt.
        let mut hours = (8, 18);
        for entry in self.dates().flat_map(|d| self.entries(d)) {
            hours.0 = hours.0.min(entry.start.hour());
            hours.1 = hours.1.max(entry.end.hour() + 1);
        }
        ui.horizontal(|ui| {
            let n = if self.weekend { 7. } else { 5. };
            let w = (ui.available_width() - (n - 1.) * ui.spacing().item_spacing.x) / n;
            for day in self.dates() {
                if self.day_card(ui, day, lang, &p, w, hours) {
                    self.select(day);
                }
            }
        });
        ui.add_space(14.);
        if self.journal.invalid_pattern {
            ui.colored_label(p.fail_text, tr(lang, "week_regex_invalid"));
        }
        if self.journal.unreadable > 0 {
            ui.colored_label(
                p.warn_text,
                tr_fmt(
                    lang,
                    "week_unreadable",
                    &[&self.journal.unreadable.to_string()],
                ),
            );
        }
        let day = self.selected;
        let entries = self.entries(day);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("{}, {}", weekday(day, lang), date(day, lang)))
                    .size(15.)
                    .strong(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.weak(count(lang, entries.len()));
            });
        });
        ui.add_space(7.);
        let mut clicked = None;
        let mut toggle = None;
        let mut reveal = None;
        let selected = entries
            .iter()
            .find(|e| Some(&e.id) == self.session.as_ref())
            .or(entries.first());
        egui::ScrollArea::vertical()
            .id_salt(("journal", day))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if entries.is_empty() {
                    ui.vertical_centered(|ui| {
                        ui.add_space(40.);
                        ui.weak(tr(lang, "week_empty"));
                    });
                    return;
                }
                let is_selected = |e: &Entry| selected.is_some_and(|s| s.id == e.id);
                let mut show_row = |ui: &mut Ui, entry: &Entry| {
                    row(ui, entry, is_selected(entry), &p, |ui| {
                        if let Some(target) = resolve(&entry.id) {
                            target.button(ui, lang, TERMINAL_FOCUS, &mut actions);
                        }
                    })
                };
                for group in groups(entries) {
                    let first = group[0];
                    if let Some(ticket) = first.ticket.as_deref().filter(|_| group.len() > 1) {
                        let expanded = self.expanded.contains(ticket);
                        let active = group.iter().any(|e| is_selected(e));
                        if group_header(ui, &group, expanded, active, lang, &p) {
                            toggle = Some(ticket.to_owned());
                            if !active {
                                clicked = Some((day, first.id.clone()));
                            }
                        }
                        if expanded {
                            ui.indent(ticket, |ui| {
                                for entry in group {
                                    if show_row(ui, entry) {
                                        clicked = Some((day, entry.id.clone()));
                                    }
                                }
                            });
                        }
                    } else if show_row(ui, first) {
                        clicked = Some((day, first.id.clone()));
                    }
                    ui.add_space(5.);
                }
                if let Some(s) = selected {
                    ui.add_space(8.);
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        let name = s.ticket.as_ref().unwrap_or(&s.title);
                        ui.add(
                            egui::Label::new(RichText::new(name).color(color(s, &p)).strong())
                                .truncate(),
                        );
                        ui.weak(tr(lang, "week_related"));
                    });
                    ui.horizontal_wrapped(|ui| {
                        for d in self.dates() {
                            for item in self.entries(d).iter().filter(|e| s.same_topic(e)) {
                                let text = format!("{}  {}", weekday_short(d, lang), item.times());
                                if ui
                                    .selectable_label(day == d && item.id == s.id, text)
                                    .on_hover_text(&item.title)
                                    .clicked()
                                {
                                    clicked = Some((d, item.id.clone()));
                                    reveal = item.ticket.clone();
                                }
                            }
                        }
                    });
                }
            });
        if let Some((date, id)) = clicked {
            self.select(date);
            if let Some(ticket) = reveal {
                self.expanded.insert(ticket);
            }
            self.session = Some(id);
        }
        if let Some(ticket) = toggle {
            if !self.expanded.remove(&ticket) {
                self.expanded.insert(ticket);
            }
        }
        actions
    }

    fn day_card(
        &self,
        ui: &mut Ui,
        day: NaiveDate,
        lang: Language,
        p: &MrPalette,
        width: f32,
        hours: (u32, u32),
    ) -> bool {
        let entries = self.entries(day);
        let selected = day == self.selected;
        let (r, resp) = card(ui, vec2(width, 82.), selected, p.run_icon, p);
        let label = format!(
            "{}, {} · {}",
            weekday(day, lang),
            date(day, lang),
            count(lang, entries.len())
        );
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, &label));
        let paint = ui.painter();
        let text = format!("{}  {:02}", weekday_short(day, lang), day.day());
        paint.text(
            r.min + vec2(11., 9.),
            Align2::LEFT_TOP,
            text,
            FontId::proportional(14.),
            if self.journal.today == day {
                p.run_text
            } else {
                p.title
            },
        );
        paint.text(
            r.left_bottom() + vec2(11., -9.),
            Align2::LEFT_BOTTOM,
            count(lang, entries.len()),
            FontId::proportional(11.5),
            p.text2,
        );
        let track = Rect::from_center_size(r.center(), vec2(width - 22., 7.));
        paint.rect_filled(track, 3., p.track);
        let x = |time: &chrono::DateTime<chrono::FixedOffset>| {
            let hour = time.hour() as f32 + time.minute() as f32 / 60.;
            track.left() + track.width() * (hour - hours.0 as f32) / (hours.1 - hours.0) as f32
        };
        for e in entries {
            let left = x(&e.start).min(track.right() - 2.);
            let right = x(&e.end).max(left + 2.).min(track.right());
            paint.rect_filled(
                Rect::from_min_max(pos2(left, track.top()), pos2(right, track.bottom())),
                2.,
                color(e, p),
            );
        }
        if selected {
            paint.line_segment(
                [
                    r.left_bottom() + vec2(5., -1.),
                    r.right_bottom() - vec2(5., 1.),
                ],
                Stroke::new(2., p.run_icon),
            );
        }
        resp.on_hover_text(label).clicked()
    }
}

fn card(
    ui: &mut Ui,
    size: egui::Vec2,
    selected: bool,
    accent: Color32,
    p: &MrPalette,
) -> (Rect, egui::Response) {
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if selected {
        p.column.lerp_to_gamma(accent, 0.10)
    } else {
        p.column
    };
    let line = if selected || resp.hovered() {
        accent
    } else {
        p.line
    };
    ui.painter()
        .rect(r, 7., bg, Stroke::new(1., line), egui::StrokeKind::Inside);
    (r, resp.on_hover_cursor(egui::CursorIcon::PointingHand))
}

fn group_header(
    ui: &mut Ui,
    group: &[&Entry],
    expanded: bool,
    selected: bool,
    lang: Language,
    p: &MrPalette,
) -> bool {
    let ticket = group[0].ticket.as_deref().unwrap_or_default();
    let accent = color(group[0], p);
    let (r, resp) = card(ui, vec2(ui.available_width(), 46.), selected, accent, p);
    let sessions = count(lang, group.len());
    let duration = duration_text(total(group));
    let label = format!("{ticket} · {sessions} · {duration}");
    resp.widget_info(|| WidgetInfo::labeled(Role::DisclosureTriangle, true, &label));
    ui.ctx()
        .accesskit_node_builder(resp.id, |node| node.set_expanded(expanded));
    if ui.is_rect_visible(r) {
        let y = r.center().y;
        let angle = if expanded {
            0.
        } else {
            -std::f32::consts::FRAC_PI_2
        };
        icon_image(ICON_CHEVRON_DOWN, 14., accent)
            .rotate(angle, vec2(0.5, 0.5))
            .paint_at(
                ui,
                Rect::from_center_size(pos2(r.left() + 20., y), vec2(14., 14.)),
            );
        let paint = ui.painter();
        let time = paint.text(
            pos2(r.right() - 15., y),
            Align2::RIGHT_CENTER,
            duration,
            FontId::proportional(14.),
            p.title,
        );
        let count = paint.text(
            pos2(time.left() - 22., y),
            Align2::RIGHT_CENTER,
            sessions,
            FontId::proportional(12.),
            p.text2,
        );
        let left = r.left() + 38.;
        let clip = Rect::from_min_max(r.min, pos2(count.left() - 12., r.bottom()));
        paint.with_clip_rect(clip).text(
            pos2(left, y),
            Align2::LEFT_CENTER,
            ticket,
            FontId::proportional(14.),
            accent,
        );
    }
    resp.on_hover_text(format!("{label}\n{}", tr(lang, "week_duration_hint")))
        .clicked()
}

fn row(
    ui: &mut Ui,
    e: &Entry,
    selected: bool,
    p: &MrPalette,
    action: impl FnOnce(&mut Ui),
) -> bool {
    let accent = color(e, p);
    let (r, resp) = card(ui, vec2(ui.available_width(), 64.), selected, accent, p);
    let provider = Provider::from_key(&e.id);
    let times = e.times();
    let label = format!(
        "{times}  {}  {}  {}  {}",
        e.ticket.as_deref().unwrap_or(""),
        e.title,
        e.repo,
        provider.label()
    );
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, &label));
    if ui.is_rect_visible(r) {
        // Die Innenbereiche dürfen den Cursor der Liste nicht zurück auf
        // die Unterkante des Anbieterlabels setzen.
        let ui = &mut ui.new_child(egui::UiBuilder::new().id_salt(&e.id).max_rect(r));
        let paint = ui.painter();
        let y = r.center().y;
        paint.text(
            pos2(r.left() + 14., y - 9.),
            Align2::LEFT_CENTER,
            times,
            FontId::proportional(13.),
            p.title,
        );
        paint.text(
            pos2(r.left() + 14., y + 10.),
            Align2::LEFT_CENTER,
            duration_text(e.end - e.start),
            FontId::proportional(11.5),
            p.text2,
        );
        let x = r.left() + 126.;
        paint.rect_filled(
            Rect::from_center_size(pos2(x, y), vec2(3., 38.)),
            1.,
            accent,
        );
        let right = r.right() - 198.;
        let area = Rect::from_min_max(pos2(x + 12., y - 22.), pos2(right, y + 22.));
        ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
            ui.style_mut().interaction.selectable_labels = false;
            ui.horizontal(|ui| {
                if let Some(ticket) = &e.ticket {
                    egui::Frame::new()
                        .fill(accent.gamma_multiply(0.13))
                        .corner_radius(4)
                        .inner_margin(egui::Margin::symmetric(6, 2))
                        .show(ui, |ui| {
                            ui.set_max_width(ui.available_width() * 0.5);
                            ui.add(
                                egui::Label::new(RichText::new(ticket).size(12.).color(accent))
                                    .truncate(),
                            );
                        });
                }
                let title = e
                    .ticket
                    .as_deref()
                    .and_then(|t| e.title.strip_prefix(t))
                    .map(|s| s.trim_start_matches([' ', '·', '-', ':']))
                    .unwrap_or(&e.title);
                ui.add(egui::Label::new(RichText::new(title).size(13.).strong()).truncate());
            });
            ui.horizontal(|ui| {
                ui.scope(|ui| {
                    if e.branch.is_some() {
                        ui.set_max_width(ui.available_width() * 0.5);
                    }
                    ui.add(
                        egui::Label::new(RichText::new(&e.repo).size(11.5).color(p.text2))
                            .truncate(),
                    );
                });
                if let Some(branch) = &e.branch {
                    ui.add(icon_image(ICON_GIT_BRANCH, 12., p.text2));
                    ui.add(
                        egui::Label::new(
                            RichText::new(branch).monospace().size(11.5).color(p.text2),
                        )
                        .truncate(),
                    );
                }
            });
        });
        let area = Rect::from_min_size(pos2(right + 8., y - 10.), vec2(90., 20.));
        ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
            ui.style_mut().interaction.selectable_labels = false;
            crate::ui::claude_sessions::provider_label(ui, provider);
        });
        let area = Rect::from_center_size(pos2(r.right() - 58., y), vec2(92., 26.));
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(area)
                .layout(egui::Layout::centered_and_justified(
                    egui::Direction::TopDown,
                )),
            action,
        );
    }
    resp.on_hover_text(format!(
        "{}\n{}  {}",
        e.title,
        e.repo,
        e.branch.as_deref().unwrap_or("")
    ))
    .clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(day: NaiveDate, hour: u32, id: &str, ticket: &str) -> Entry {
        let start = day
            .and_hms_opt(hour, 0, 0)
            .unwrap()
            .and_utc()
            .fixed_offset();
        Entry {
            id: id.into(),
            title: format!("{ticket} Test"),
            ticket: Some(ticket.into()),
            repo: "repo".into(),
            branch: Some("main".into()),
            start,
            end: start + chrono::Duration::minutes(30),
        }
    }

    fn click(view: &mut View, label: &str) {
        assert_eq!(
            click_with(view, label, |_| None),
            ClaudeSessionActions::default()
        );
    }

    fn click_with<'a>(
        view: &mut View,
        label: &str,
        resolve: impl Fn(&str) -> Option<SessionTarget<'a>>,
    ) -> ClaudeSessionActions {
        let mut actions = ClaudeSessionActions::default();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        egui_extras::install_image_loaders(&ctx);
        let config = AppConfig {
            language: Language::De,
            ..Default::default()
        };
        let mut target = None;
        for frame in 0..4 {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(920., 560.))),
                ..Default::default()
            };
            if frame == 3 {
                let pos = target.unwrap_or_else(|| panic!("Widget fehlt: {label}"));
                input.events.push(egui::Event::PointerMoved(pos));
                for pressed in [true, false] {
                    input.events.push(egui::Event::PointerButton {
                        pos,
                        pressed,
                        button: egui::PointerButton::Primary,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
            }
            let mut output = ctx.run_ui(input, |ui| {
                actions = view.show(ui, &config, false, &resolve);
            });
            output.textures_delta.clear();
            assert!(
                output
                    .platform_output
                    .accesskit_update
                    .iter()
                    .flat_map(|u| &u.nodes)
                    .filter_map(|(_, n)| n.bounds())
                    .all(|b| b.x1 <= 921.0),
                "Widget ragt rechts aus dem Fenster"
            );
            let mut rows = output
                .platform_output
                .accesskit_update
                .iter()
                .flat_map(|u| &u.nodes)
                .filter(|(_, node)| {
                    node.label()
                        .is_some_and(|s| s.contains("–") && s.contains("  ABC-1 "))
                })
                .filter_map(|(_, node)| node.bounds())
                .collect::<Vec<_>>();
            rows.sort_by(|a, b| a.y0.total_cmp(&b.y0));
            if label == "Fortsetzen" {
                assert_eq!(rows.len(), 2);
            }
            for pair in rows.windows(2) {
                assert!(
                    pair[0].y1 < pair[1].y0,
                    "Session-Karten überlappen: {pair:?}"
                );
            }
            target = output
                .platform_output
                .accesskit_update
                .iter()
                .flat_map(|u| &u.nodes)
                .find(|(_, n)| n.label().or(n.value()).is_some_and(|s| s.contains(label)))
                .and_then(|(_, n)| n.bounds())
                .map(|r| pos2(((r.x0 + r.x1) * 0.5) as f32, ((r.y0 + r.y1) * 0.5) as f32));
        }
        actions
    }

    #[test]
    fn resume_button_keeps_day_and_row_selection() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let mut view = View::new(Journal {
            today,
            days: [(
                today,
                vec![
                    entry(today, 8, "one", "ABC-1"),
                    entry(today, 9, "codex:two", "ABC-1"),
                ],
            )]
            .into(),
            unreadable: 0,
            invalid_pattern: false,
        });
        view.expanded.insert("ABC-1".into());
        view.session = Some("one".into());
        let history = codex_history();
        let actions = click_with(&mut view, "Fortsetzen", |id| {
            (id == history.session.id).then_some(SessionTarget::Resume(&history))
        });
        assert_eq!(actions.resume, Some(history));
        assert_eq!(view.session.as_deref(), Some("one"));
        assert!(view.expanded.contains("ABC-1"));
    }

    fn codex_history() -> SessionEntry {
        SessionEntry {
            session: crate::claude_sessions::AiSession {
                id: "codex:two".into(),
                title: "Test".into(),
                cwd: "/start".into(),
                work_dirs: vec!["/repo".into()],
                git_branch: None,
                last_activity: 1,
                last_prompt: None,
                rollout: None,
            },
            repo_path: "/repo".into(),
            repo_name: "repo".into(),
            is_worktree: true,
        }
    }

    #[test]
    fn terminal_click_cannot_resume_a_session_that_just_closed() {
        let history = codex_history();
        let live = LiveSession {
            pid: 0,
            session_id: history.session.id.clone(),
            cwd: "/repo".into(),
            status: crate::claude_live::LiveStatus::Idle,
            status_since_ms: 0,
            name: None,
            proc_start: None,
        };
        for closed in [false, true] {
            let ctx = egui::Context::default();
            let mut actions = ClaudeSessionActions::default();
            for pressed in [None, Some(true), Some(false)] {
                let mut input = egui::RawInput::default();
                if let Some(pressed) = pressed {
                    let pos = pos2(20., 15.);
                    input.events.push(egui::Event::PointerMoved(pos));
                    input.events.push(egui::Event::PointerButton {
                        pos,
                        pressed,
                        button: egui::PointerButton::Primary,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
                ctx.run_ui(input, |ui| {
                    let target = if closed && pressed == Some(false) {
                        SessionTarget::Resume(&history)
                    } else {
                        SessionTarget::Open(&live)
                    };
                    target.button(ui, Language::De, true, &mut actions);
                })
                .drop_without_applying_deltas();
            }
            assert_eq!(actions.resume, None);
            assert_eq!(
                actions.focus_codex,
                (!closed).then(|| live.session_id.clone())
            );
        }
    }

    #[test]
    fn daily_groups_skip_gaps_overlaps_and_unticketed_sessions() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let mut rows = vec![
            entry(day, 8, "one", "ABC-1"),
            entry(day, 9, "two", "ABC-2"),
            entry(day, 9, "three", "ABC-1"),
            entry(day, 10, "four", "ABC-1"),
            entry(day, 11, "five", ""),
            entry(day, 12, "six", ""),
            entry(day, 13, "codex:seven", "ABC-1"),
        ];
        rows[0].end = rows[0].start + chrono::Duration::minutes(135);
        rows[4].ticket = None;
        rows[5].ticket = None;
        let groups = groups(&rows);
        assert_eq!(
            groups.iter().map(Vec::len).collect::<Vec<_>>(),
            [4, 1, 1, 1]
        );
        assert_eq!(duration_text(total(&groups[0])), "3 h 00 min");
        assert_eq!(duration_text(total(&groups[1])), "30 min");
    }

    #[test]
    fn ticket_group_expands_collapses_and_reveals_related_sessions() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let tomorrow = today + Days::new(1);
        let mut view = View::new(Journal {
            today,
            days: [
                (
                    today,
                    vec![
                        entry(today, 8, "dev", "ABC-1"),
                        entry(today, 10, "codex:review", "ABC-1"),
                    ],
                ),
                (tomorrow, vec![entry(tomorrow, 9, "other", "ABC-1")]),
            ]
            .into(),
            unreadable: 0,
            invalid_pattern: false,
        });
        let header = "ABC-1 · 2 Sessions · 1 h 00 min";
        click(&mut view, header);
        assert!(view.expanded.contains("ABC-1"));
        click(&mut view, "10:00–10:30  ABC-1");
        assert_eq!(view.session.as_deref(), Some("codex:review"));
        click(&mut view, header);
        assert!(view.expanded.is_empty());
        click(&mut view, "Di  09:00–09:30");
        assert_eq!(view.selected, tomorrow);
        click(&mut view, "Mo  10:00–10:30");
        assert!(view.expanded.contains("ABC-1"));
        assert_eq!(view.session.as_deref(), Some("codex:review"));
    }

    #[test]
    fn journal_follows_a_ticket_across_providers_and_navigates_new_year() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
        let tomorrow = today + Days::new(1);
        let mut view = View::new(Journal {
            today,
            days: [
                (
                    today,
                    vec![
                        entry(today, 8, "one", "ABC-12"),
                        entry(today, 10, "two", "ABC-13"),
                    ],
                ),
                (tomorrow, vec![entry(tomorrow, 9, "codex:three", "ABC-13")]),
            ]
            .into(),
            unreadable: 0,
            invalid_pattern: false,
        });
        assert_eq!(view.dates().count(), 5);
        assert!(view
            .status(Language::De)
            .starts_with("2 Tickets · 3 Sessions"));
        let long = &mut view.journal.days.get_mut(&today).unwrap()[0];
        long.ticket = None;
        long.title = "Eine sehr lange Session ".repeat(30);
        long.repo = "repository-".repeat(30);
        long.branch = Some("branch-".repeat(40));
        assert!(view
            .status(Language::De)
            .starts_with("1 Ticket · 3 Sessions"));
        click(&mut view, "10:00–10:30");
        assert_eq!(view.session.as_deref(), Some("two"));
        click(&mut view, "Do  09:00–09:30");
        assert_eq!(view.selected, tomorrow);
        assert_eq!(view.session.as_deref(), Some("codex:three"));
        click(&mut view, "Sa / So");
        assert_eq!(view.dates().count(), 7);
        click(&mut view, "Sonntag, 3. Januar 2027");
        assert_eq!(view.selected.iso_week().week(), 53);
        assert_eq!(view.selected.day(), 3);
        click(&mut view, "Sa / So");
        assert_eq!(view.selected.day(), 1);
        click(&mut view, "Nächste Woche");
        assert_eq!(view.selected.iso_week().week(), 1);
        assert_eq!(view.selected.day(), 8);
        click(&mut view, "Diese Woche");
        assert_eq!(view.selected, today);
    }
}
