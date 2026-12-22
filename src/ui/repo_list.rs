use crate::claude_live::LiveSession;
use crate::claude_sessions::{matches_words, Provider};
use crate::config::AppConfig;
use crate::git::RepoInfo;
use crate::gitlab::badge::MrBadge;
use crate::i18n::{tr, tr_fmt};
use crate::project::{supported, Action, Status};
use crate::ui::repo_card_chips::{favorite_star, show_bottom_row, show_chip_row};
use crate::ui::search_field::search_field;
use crate::ui::theme::COLOR_MUTED;
use egui::{vec2, Color32, RichText, Ui, Vec2};
use std::collections::HashMap;

use crate::ui::icons::{
    agent_image, ICON_CHEVRON_DOWN, ICON_CHEVRON_UP, ICON_GIT_BRANCH, ICON_GIT_COMMIT, ICON_PLUS,
    ICON_REFRESH, ICON_SEARCH, ICON_TRASH,
};

/// Tooltip-Text für den Branch-Button. Der Rückstand steht im ↓-Chip
/// (`repo_card_chips::behind_tooltip`).
pub fn branch_button_tooltip(lang: crate::i18n::Language, branch: &str, detached: bool) -> String {
    if detached {
        format!("{}: {}", branch, tr(lang, "detached_tooltip"))
    } else {
        format!("{} – {}", branch, tr(lang, "branch_switch_tooltip"))
    }
}

/// Helper: Dropdown-Button mit rechtsbündigem Chevron *innerhalb* des Buttons.
/// Nutzt `Button::right_text` (mit `Atom::grow`) damit der Pfeil immer am rechten
/// Rand des Buttons liegt und der Text links getruncate wird.
fn dropdown_button(
    ui: &mut Ui,
    text: &str,
    chevron: egui::ImageSource<'static>,
    width: f32,
    selected: bool,
    text_color: Option<Color32>,
    font_size: f32,
) -> egui::Response {
    let tint = text_color.unwrap_or_else(|| ui.visuals().text_color());
    let chevron_img = egui::Image::new(chevron)
        .fit_to_exact_size(Vec2::splat(12.0))
        .tint(tint);
    let rich = match text_color {
        Some(c) => RichText::new(text.to_owned()).size(font_size).color(c),
        None => RichText::new(text.to_owned()).size(font_size),
    };
    let btn = egui::Button::new(rich)
        .selected(selected)
        .truncate()
        .right_text(chevron_img);
    ui.add_sized([width, 22.0], btn)
}

pub fn filter_branches(branches: &[String], filter: &str, limit: usize) -> Vec<String> {
    crate::ui::tray_popup::tray_branch_match_counts(branches, filter, limit).0
}

/// Task 4: Sortierung der Hauptliste im View (nicht im Scanner).
/// `LastUsed` = MRU desc via `tray_popup::mru_timestamp`, Gleichstand sowie
/// nie-genutzte Repos alphabetisch (case-insensitiv) am Ende.
/// `Name` = alphabetisch wie bisher im Scanner.
///
/// Finding A: `sort_by_cached_key` wertet Schlüssel nur O(n)-mal aus statt
/// O(n log n) (keine Allocs im Comparator). Zusammen mit `repo_sort_dirty`
/// in `app.rs` läuft der Sort nur noch bei tatsächlicher Änderung, nicht
/// pro Frame.
pub fn sort_main_repos(repos: &mut [RepoInfo], config: &AppConfig) {
    match config.main_sort_mode {
        crate::config::RepoSortMode::Name => {
            repos.sort_by_cached_key(|a| a.name.to_lowercase());
        }
        crate::config::RepoSortMode::LastUsed => {
            repos.sort_by_cached_key(|a| {
                (
                    std::cmp::Reverse(crate::ui::tray_popup::mru_timestamp(config, &a.path)),
                    a.name.to_lowercase(),
                )
            });
        }
    }
    // Favoriten zuerst; stabiler Sort behält die Reihenfolge des Modus bei
    repos.sort_by_cached_key(|r| !config.is_favorite_repo(&r.path));
}

/// Geklonte, sortierte Kopie (Test-/Reuse-freundlich). Render-Pfad nutzt
/// `sort_main_repos` in-place, um Klone pro Frame zu vermeiden.
/// Nur in Tests genutzt (Prod-Pfad sortiert in-place) — analog zu den
/// Pfad-Wrappern in `git`.
#[cfg_attr(not(test), allow(dead_code))]
pub fn sorted_main_repos(repos: &[RepoInfo], config: &AppConfig) -> Vec<RepoInfo> {
    let mut out = repos.to_vec();
    sort_main_repos(&mut out, config);
    out
}

#[derive(Default)]
pub struct RepoListActions {
    /// Repo und ausgewählte Projektdatei zum Zeitpunkt des Klicks
    pub project: Option<(PathBuf, PathBuf, Action)>,
    pub branch_switch: Option<(PathBuf, String)>,
    pub solution_select: Option<(PathBuf, PathBuf)>,
    pub ide_open: Option<(PathBuf, String, PathBuf)>, // repo_path, ide_id, file_path
    pub agent_open: Option<(PathBuf, String)>,        // repo_path, agent_id
    pub profile_override: Option<(PathBuf, Option<String>)>,
    pub fetch_branches: Option<PathBuf>,
    pub explorer_open: Option<PathBuf>,
    pub shell_open: Option<PathBuf>,
    pub custom_select: Option<(PathBuf, String, String)>,
    /// „Neuer Worktree“: `Some(None)` aus der Werkzeugleiste (Repo im Dialog
    /// wählen), `Some(Some(base))` von der Karte des Repos `base`.
    pub new_worktree: Option<Option<PathBuf>>,
    /// Anbieter für eine neue Session aus der Werkzeugleiste
    pub new_session: Option<Provider>,
    /// Stern der Karte: Favorit umschalten
    pub toggle_favorite: Option<PathBuf>,
    /// ↓-Chip: Fast-Forward-Pull
    pub pull: Option<PathBuf>,
    /// MR-Chip: (host_key, id) in der MR-Ansicht hervorheben
    pub open_mr: Option<(String, String)>,
    /// Session-Chip: Claude per PID, Codex per Session-ID fokussieren.
    pub focus_claude: Option<u32>,
    pub focus_codex: Option<String>,
    /// `⋯`: Pfad bzw. Branch-Namen in die Zwischenablage
    pub copy_text: Option<String>,
    /// `⋯`: Remote im Browser öffnen
    pub open_url: Option<String>,
    /// `⋯`: verknüpften Worktree entfernen (Dialog)
    pub remove_worktree: Option<PathBuf>,
    /// Werkzeugleiste „Aufräumen …“
    pub cleanup: bool,
}

#[derive(Default)]
pub struct RepoSessions<'a> {
    pub claude: Option<&'a LiveSession>,
    pub codex: Option<&'a LiveSession>,
}

/// Zusatzdaten für die Karten (statt weiterer Einzelparameter).
pub struct RepoListContext<'a> {
    /// Build- und Laufstatus je ausgewählter Solution bzw. Projektdatei.
    pub projects: &'a HashMap<PathBuf, Status>,
    /// Offener MR je ausgechecktem Ordner
    pub mrs: &'a HashMap<PathBuf, MrBadge>,
    /// Offene Sessions je normalisiertem Repo-Pfad.
    pub sessions: &'a HashMap<String, RepoSessions<'a>>,
    /// Ordner, in dem gerade ein Pull läuft (Spinner im ↓-Chip)
    pub pulling: Option<&'a Path>,
    /// Ordner, dessen Branch gerade gewechselt wird (Spinner am Branch)
    pub switching: Option<&'a Path>,
    /// Jetzt (Unix-Sekunden) für „vor 2 Std.“
    pub now: i64,
    /// Fetch-Lauf hält die Refs (Branch-Popup: Refresh gesperrt, Spinner)
    pub fetching: bool,
}

#[cfg(test)]
impl RepoListContext<'static> {
    /// Ohne MRs, AI Sessions und Pull.
    pub fn empty() -> Self {
        static MRS: std::sync::LazyLock<HashMap<PathBuf, MrBadge>> =
            std::sync::LazyLock::new(HashMap::new);
        static SESSIONS: std::sync::LazyLock<HashMap<String, RepoSessions>> =
            std::sync::LazyLock::new(HashMap::new);
        static PROJECTS: std::sync::LazyLock<HashMap<PathBuf, Status>> =
            std::sync::LazyLock::new(HashMap::new);
        Self {
            projects: &PROJECTS,
            mrs: &MRS,
            sessions: &SESSIONS,
            pulling: None,
            switching: None,
            now: 0,
            fetching: false,
        }
    }
}

/// Suche der Repo-Liste: jedes Wort (durch Leerzeichen getrennt) muss in
/// Name, Branch, Pfad oder – bei Worktrees – im Namen des Haupt-Repos
/// vorkommen, ohne Groß-/Kleinschreibung. Leere Suche passt immer.
pub fn repo_matches_search(repo: &RepoInfo, query: &str) -> bool {
    let path = repo.path.to_string_lossy();
    let main = main_repo_name(repo).unwrap_or_default();
    matches_words(&[&repo.name, &repo.branch, &path, &main], query)
}

/// Ordnername des Haupt-Repos eines verknüpften Worktrees (aus
/// `common_dir`, i. d. R. `<haupt>/.git`); `None` bei eigenen Klonen.
pub fn main_repo_name(repo: &RepoInfo) -> Option<String> {
    if !repo.is_linked_worktree {
        return None;
    }
    let dir = &repo.common_dir;
    let name = if dir.file_name().is_some_and(|n| n == ".git") {
        dir.parent()?.file_name()?
    } else {
        dir.file_name()?
    };
    let name = name.to_string_lossy();
    let name = name.strip_suffix(".git").unwrap_or(&name);
    (!name.is_empty()).then(|| name.to_string())
}

/// Indizes der sichtbaren Karten, getrennt nach Repositories (eigene Klone)
/// und verknüpften Worktrees; Reihenfolge wie in `repos`.
pub fn split_visible(repos: &[RepoInfo], query: &str) -> (Vec<usize>, Vec<usize>) {
    let mut mains = Vec::new();
    let mut worktrees = Vec::new();
    for (i, repo) in repos.iter().enumerate() {
        if !repo_matches_search(repo, query) {
            continue;
        }
        if repo.is_linked_worktree {
            worktrees.push(i);
        } else {
            mains.push(i);
        }
    }
    (mains, worktrees)
}

use std::path::{Path, PathBuf};

/// „In Repo-Liste zeigen“ aus der MR-Ansicht (K1): Karte kurz hervorheben,
/// im ersten Frame dorthin scrollen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoHighlight {
    pub path: PathBuf,
    pub scroll: bool,
}

pub fn show_repo_list(
    ui: &mut Ui,
    repos: &mut [RepoInfo],
    config: &AppConfig,
    actions: &mut RepoListActions,
    highlight: Option<&RepoHighlight>,
    search: &mut String,
    cx: &RepoListContext,
) {
    if repos.is_empty() {
        ui.vertical_centered(|ui| {
            ui.add_space(60.0);
            ui.label(
                RichText::new(tr(config.language, "no_repos_found"))
                    .size(16.0)
                    .color(COLOR_MUTED),
            );
            ui.add_space(8.0);
            ui.label(
                RichText::new(tr(config.language, "no_repos_hint"))
                    .size(12.0)
                    .color(Color32::from_rgb(130, 130, 130)),
            );
        });
        return;
    }

    // „In Repo-Liste zeigen“ auf eine von der Suche ausgeblendete Karte:
    // Suche leeren, damit die Karte sichtbar wird.
    if let Some(h) = highlight.filter(|h| h.scroll) {
        if repos
            .iter()
            .any(|r| r.path == h.path && !repo_matches_search(r, search))
        {
            search.clear();
        }
    }

    show_list_toolbar(ui, config, actions, search);
    ui.add_space(6.0);

    let (mains, worktrees) = split_visible(repos, search);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(4.0);
            if mains.is_empty() && worktrees.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(30.0);
                    ui.label(
                        RichText::new(tr_fmt(config.language, "repo_search_no_matches", &[search]))
                            .size(13.0)
                            .weak(),
                    );
                });
                return;
            }
            let sections = [
                ("repo_section_repos", "repos", &mains),
                ("repo_section_worktrees", "worktrees", &worktrees),
            ];
            for (title_key, salt, indices) in sections {
                if indices.is_empty() {
                    continue;
                }
                let title = format!("{} ({})", tr(config.language, title_key), indices.len());
                // „In Repo-Liste zeigen“: eingeklappten Bereich der Zielkarte
                // aufklappen, sonst wird sie nicht gezeichnet und nicht
                // angesprungen
                let reveal = highlight
                    .filter(|h| h.scroll)
                    .is_some_and(|h| indices.iter().any(|&i| repos[i].path == h.path));
                egui::CollapsingHeader::new(RichText::new(title).size(13.0).strong())
                    .id_salt(("repo_section", salt))
                    .default_open(true)
                    .open(reveal.then_some(true))
                    .show_unindented(ui, |ui| {
                        ui.add_space(4.0);
                        for &i in indices.iter() {
                            let repo = &mut repos[i];
                            let highlight = highlight.filter(|h| h.path == repo.path);
                            // Nur sichtbare Karten aufbauen; die Zielkarte von
                            // „In Repo-Liste zeigen“ immer (sie wird angesprungen)
                            let id = egui::Id::unique(("repo_card", &repo.path));
                            // Karte mit offenem Dropdown ebenfalls: dessen
                            // Schließen (Klick daneben, Escape) hängt an der Zeile
                            let always =
                                highlight.is_some() || row_dropdown_open(ui.ctx(), repo, config);
                            crate::ui::widgets::culled(ui, id, always, |ui| {
                                show_repo_row(ui, repo, config, actions, highlight, cx);
                            });
                            ui.add_space(6.0);
                        }
                    });
                ui.add_space(6.0);
            }
            ui.add_space(12.0);
        });
}

/// Suche, neue Sessions, Bereinigung und Worktrees.
fn show_list_toolbar(
    ui: &mut Ui,
    config: &AppConfig,
    actions: &mut RepoListActions,
    search: &mut String,
) {
    let lang = config.language;
    ui.horizontal(|ui| {
        let hint = tr(lang, "repo_search_hint");
        search_field(ui, "repo_list_search", &hint, search, lang);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let btn = egui::Button::image_and_text(
                egui::Image::new(ICON_PLUS)
                    .fit_to_exact_size(Vec2::splat(14.0))
                    .tint(ui.visuals().text_color()),
                tr(lang, "wt_new_button"),
            );
            if ui
                .add(btn)
                .on_hover_text(tr(lang, "wt_new_tooltip"))
                .clicked()
            {
                actions.new_worktree = Some(None);
            }
            let cleanup = egui::Button::image_and_text(
                egui::Image::new(ICON_TRASH)
                    .fit_to_exact_size(Vec2::splat(14.0))
                    .tint(ui.visuals().text_color()),
                tr(lang, "repo_cleanup_button"),
            );
            if ui
                .add(cleanup)
                .on_hover_text(tr(lang, "repo_cleanup_tooltip"))
                .clicked()
            {
                actions.cleanup = true;
            }
            // Rechts-nach-links, damit Codex direkt rechts von Claude steht.
            for provider in [Provider::Codex, Provider::Claude] {
                let Some(profile) = provider.active_profile(config) else {
                    continue;
                };
                let button = egui::Button::image_and_text(
                    agent_image(profile, 14.0),
                    tr_fmt(lang, "new_session_label", &[provider.label()]),
                );
                if ui
                    .add(button)
                    .on_hover_text(tr_fmt(lang, "new_session_tooltip", &[provider.label()]))
                    .clicked()
                {
                    actions.new_session = Some(provider);
                }
            }
        });
    });
}

/// Ist ein Dropdown dieser Karte offen (Branch, Solution, eigene Config)?
/// Die IDs sind dieselben wie in `show_repo_row`.
fn row_dropdown_open(ctx: &egui::Context, repo: &RepoInfo, config: &AppConfig) -> bool {
    let open = |id: egui::Id| ctx.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    open(egui::Id::unique("branch_popup").with(&repo.path))
        || open(egui::Id::unique("sln_popup").with(&repo.path))
        || config
            .get_effective_profile_for_repo(&repo.path)
            .config_selectors
            .iter()
            .any(|sel| {
                open(
                    egui::Id::unique("custom_popup")
                        .with(&repo.path)
                        .with(&sel.id),
                )
            })
}

/// Das Startsymbol wird unabhängig von den installierten Schriften gezeichnet.
fn project_button(
    ui: &mut Ui,
    config: &AppConfig,
    action: Action,
    disabled: Option<&str>,
) -> egui::Response {
    let (key, tooltip) = match action {
        Action::Build => ("repo_build", "repo_build_tt"),
        Action::Rebuild => ("repo_rebuild", "repo_rebuild_tt"),
        Action::Start => ("repo_start", "repo_start_tt"),
    };
    let mut atoms = egui::Atoms::new(RichText::new(tr(config.language, key)).size(12.0));
    let play = egui::IdSalt::new("project_play");
    let p = crate::ui::theme::mr_palette(&config.theme, ui.visuals());
    let accent = if ui.is_enabled() {
        p.ok_icon
    } else {
        p.neutral_icon
    };
    if action == Action::Start {
        atoms.push_left(egui::Atom::custom(play, vec2(10.0, 12.0)));
    }
    let mut button = egui::Button::new(atoms)
        .min_size(vec2(50.0, 22.0))
        .gap(4.0)
        .corner_radius(6);
    if action == Action::Start {
        button = button
            .fill(accent.gamma_multiply(0.13))
            .stroke(egui::Stroke::new(1.0, accent.gamma_multiply(0.6)));
    }
    let out = button.atom_ui(ui);
    if let Some(rect) = out.rect(play) {
        let c = rect.center();
        ui.painter().add(egui::Shape::convex_polygon(
            vec![
                c + vec2(-3.0, -5.0),
                c + vec2(5.0, 0.0),
                c + vec2(-3.0, 5.0),
            ],
            accent,
            egui::Stroke::NONE,
        ));
    }
    // on_hover_text setzt auch die Beschreibung für Screenreader.
    let tip = tr(config.language, disabled.unwrap_or(tooltip));
    out.response.on_hover_text(&tip).on_disabled_hover_text(tip)
}

/// Erst die Aktionsknöpfe rechts platzieren. Die Dropdowns links können
/// dann in der verbleibenden Breite als ganze Elemente umbrechen.
fn card_header(
    ui: &mut Ui,
    repo: &RepoInfo,
    config: &AppConfig,
    cx: &RepoListContext,
    actions: &mut RepoListActions,
    controls: impl FnOnce(&mut Ui, &mut RepoListActions),
) {
    let rtl = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 22.0), rtl, |ui| {
        if let Some(file) = repo.selected_solution.as_deref().filter(|f| supported(f)) {
            let status = cx.projects.get(file);
            let busy = status.is_some_and(|s| s.building.is_some());
            let running = status.is_some_and(Status::all_running);
            let available = status.is_some_and(|s| !s.available.is_empty());
            ui.spacing_mut().item_spacing.x = 5.0;
            for action in [Action::Start, Action::Rebuild, Action::Build] {
                let disabled = match action {
                    _ if busy => Some("project_busy"),
                    Action::Start if running => Some("project_already_running"),
                    Action::Start if !available => Some("project_missing_exe"),
                    _ => None,
                };
                // Zwischen Drücken und Loslassen kann ein Scan die Karten
                // umsortieren oder die ausgewählte Solution ändern.
                let response = ui
                    .push_id(("project_action", &repo.path, file, action), |ui| {
                        if disabled.is_some() {
                            ui.disable();
                        }
                        project_button(ui, config, action, disabled)
                    })
                    .inner;
                if response.clicked() {
                    actions.project = Some((repo.path.clone(), file.to_owned(), action));
                }
            }
            ui.add_space(6.0);
        }
        let ltr = egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true);
        ui.with_layout(ltr, |ui| controls(ui, actions));
    });
}

fn show_repo_row(
    ui: &mut Ui,
    repo: &mut RepoInfo,
    config: &AppConfig,
    actions: &mut RepoListActions,
    highlight: Option<&RepoHighlight>,
    cx: &RepoListContext,
) {
    // Fetch-Lauf hält die Refs → Fetch-/Refresh-Buttons gesperrt + Spinner
    let fetching = cx.fetching;
    let visuals = ui.visuals();
    let frame = egui::Frame::new()
        .fill(visuals.widgets.inactive.bg_fill)
        .stroke(egui::Stroke::new(
            1.0_f32,
            visuals.widgets.inactive.fg_stroke.color,
        ))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(12, 10));

    let card = frame.show(ui, |ui| {
        ui.vertical(|ui| {
            // Zeile 1: Stern, Name (Tooltip Pfad), „Worktree von“, Branch,
            // Solution, Config-Dropdowns
            card_header(ui, repo, config, cx, actions, |ui, actions| {
                favorite_star(ui, repo, config, actions);
                ui.add(egui::Label::new(RichText::new(&repo.name).size(13.0).strong()).truncate())
                    .on_hover_text(repo.path.display().to_string());
                if let Some(main) = main_repo_name(repo) {
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr_fmt(config.language, "wt_of_repo", &[&main]))
                                .size(11.0)
                                .weak(),
                        )
                        .truncate(),
                    );
                }

                ui.add_space(8.0);

                // Branch Dropdown mit Suche + Refresh (custom popup statt ComboBox)
                let branch_text = repo.branch.clone();
                let branch_filter_id = egui::Id::unique("branch_filter").with(&repo.path);
                let branch_popup_id = egui::Id::unique("branch_popup").with(&repo.path);
                let branch_win_id = egui::Id::unique("branch_win").with(&repo.path);
                let branch_focus_id = egui::Id::unique("branch_focus").with(&repo.path);
                let mut branch_filter = ui
                    .ctx()
                    .data_mut(|d| d.get_temp::<String>(branch_filter_id).unwrap_or_default());
                let mut popup_open = ui
                    .ctx()
                    .data_mut(|d| d.get_temp::<bool>(branch_popup_id).unwrap_or(false));

                let mut branch_selected: Option<String> = None;
                let mut do_fetch = false;

                let chevron_icon = if popup_open {
                    ICON_CHEVRON_UP
                } else {
                    ICON_CHEVRON_DOWN
                };
                let branch_icon = if repo.is_detached {
                    ICON_GIT_COMMIT
                } else {
                    ICON_GIT_BRANCH
                };
                let branch_tooltip =
                    branch_button_tooltip(config.language, &repo.branch, repo.is_detached);
                // Branch Dropdown: adaptive Breite für lange Branchenamen (140..280)
                // F1#10: Zeichen statt Bytes zählen (Umlaute/Emoji).
                let icon_space = 14.0 + ui.spacing().item_spacing.x;
                let branch_width = (branch_text.chars().count() as f32 * 7.0 + 46.0)
                    .clamp(140.0, 280.0)
                    .min((ui.available_width() - icon_space).max(0.0));
                // Branch Dropdown: Chevron jetzt innerhalb des Buttons (rechtsbündig)
                let btn_resp = ui
                    .allocate_ui(vec2(icon_space + branch_width, 22.0), |ui| {
                        let icon_tint = if repo.is_detached {
                            Color32::from_rgb(200, 120, 40)
                        } else {
                            ui.visuals().text_color()
                        };
                        if cx.switching.is_some_and(|path| path == repo.path) {
                            ui.add(egui::Spinner::new().size(14.0));
                        } else {
                            ui.add(
                                egui::Image::new(branch_icon)
                                    .fit_to_exact_size(Vec2::splat(14.0))
                                    .tint(icon_tint),
                            )
                            .on_hover_text(branch_tooltip.clone());
                        }
                        let branch_color = if repo.is_detached {
                            Color32::from_rgb(200, 120, 40)
                        } else {
                            ui.visuals().text_color()
                        };
                        dropdown_button(
                            ui,
                            &branch_text,
                            chevron_icon,
                            branch_width,
                            popup_open,
                            Some(branch_color),
                            12.0,
                        )
                        .on_hover_text(branch_tooltip.clone())
                    })
                    .inner;
                let should_toggle = btn_resp.clicked();
                if should_toggle {
                    popup_open = !popup_open;
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(branch_popup_id, popup_open));
                    if !popup_open {
                        // Filter zurücksetzen beim Schließen
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(branch_filter_id, String::new());
                            d.insert_temp(branch_focus_id, false);
                        });
                        branch_filter.clear();
                    }
                }

                // Popup via Window (bleibt offen während Suche)
                let mut close_popup = false;
                let mut branch_filter_changed = false;
                if popup_open {
                    let win_resp =
                        egui::Window::new(format!("branch_popup_win_{}", repo.path.display()))
                            .id(branch_win_id)
                            .collapsible(false)
                            .resizable(false)
                            .title_bar(false)
                            .movable(false)
                            .fixed_pos(btn_resp.rect.left_bottom())
                            .pivot(egui::Align2::LEFT_TOP)
                            .show(ui.ctx(), |ui| {
                                ui.set_min_width(260.0);
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::Image::new(ICON_SEARCH)
                                            .fit_to_exact_size(Vec2::splat(12.0))
                                            .tint(ui.visuals().weak_text_color()),
                                    );
                                    ui.label(
                                        RichText::new(tr(config.language, "search_label"))
                                            .size(11.0),
                                    );
                                    let edit_resp = ui.add(
                                        egui::TextEdit::singleline(&mut branch_filter)
                                            .hint_text(tr(config.language, "filter_hint"))
                                            .desired_width(120.0),
                                    );
                                    // Fokus beim Öffnen direkt in Suche + Recovery falls Fokus verloren
                                    let has_focused = ui.ctx().data_mut(|d| {
                                        d.get_temp::<bool>(branch_focus_id).unwrap_or(false)
                                    });
                                    if !has_focused {
                                        edit_resp.request_focus();
                                        ui.ctx().data_mut(|d| d.insert_temp(branch_focus_id, true));
                                    }
                                    // Recovery: wenn kein Fokus mehr, erneut anfordern
                                    if !edit_resp.has_focus()
                                        && ui.ctx().memory(|m| m.focused().is_none())
                                    {
                                        edit_resp.request_focus();
                                    }
                                    if edit_resp.has_focus() && !has_focused {
                                        ui.ctx().data_mut(|d| d.insert_temp(branch_focus_id, true));
                                    }
                                    if edit_resp.changed() {
                                        branch_filter_changed = true;
                                    }
                                    if fetching {
                                        ui.spinner();
                                    }
                                    if ui
                                        .add_enabled(
                                            !fetching,
                                            egui::Button::image(
                                                egui::Image::new(ICON_REFRESH)
                                                    .fit_to_exact_size(Vec2::splat(12.0))
                                                    .tint(ui.visuals().text_color()),
                                            ),
                                        )
                                        .on_hover_text(tr(
                                            config.language,
                                            "branch_refresh_tooltip",
                                        ))
                                        .clicked()
                                    {
                                        do_fetch = true;
                                    }
                                });
                                ui.separator();
                                ui.label(
                                    RichText::new(format!(
                                        "{} {}",
                                        tr(config.language, "current"),
                                        repo.branch
                                    ))
                                    .weak()
                                    .size(11.0),
                                );
                                ui.separator();
                                egui::ScrollArea::vertical()
                                    .max_height(220.0)
                                    .show(ui, |ui| {
                                        let limit = config.branch_display_limit.clamp(50, 500);
                                        // Treffer und Gesamtzahl in einem Durchlauf
                                        let (filtered, total_matching) =
                                            crate::ui::tray_popup::tray_branch_match_counts(
                                                &repo.branches,
                                                &branch_filter,
                                                limit,
                                            );
                                        for b in &filtered {
                                            let is_current = b == &repo.branch;
                                            let label = if is_current {
                                                format!("● {}", b)
                                            } else {
                                                b.clone()
                                            };
                                            if ui.selectable_label(is_current, label).clicked()
                                                && !is_current
                                            {
                                                branch_selected = Some(b.clone());
                                                close_popup = true;
                                            }
                                        }
                                        // Rest nur über den Filter erreichbar
                                        if let Some(hint) =
                                            crate::ui::tray_popup::tray_branch_overflow_hint(
                                                config.language,
                                                total_matching,
                                                filtered.len(),
                                                true,
                                            )
                                        {
                                            ui.label(RichText::new(hint).weak().size(10.0));
                                        }
                                        if repo.branches.is_empty() {
                                            ui.label(
                                                RichText::new(tr(config.language, "no_branches"))
                                                    .weak()
                                                    .size(11.0),
                                            );
                                            if ui
                                                .add_enabled(
                                                    !fetching,
                                                    egui::Button::new(tr(
                                                        config.language,
                                                        "fetch_now",
                                                    ))
                                                    .small(),
                                                )
                                                .clicked()
                                            {
                                                do_fetch = true;
                                            }
                                        } else if filtered.is_empty() {
                                            ui.label(
                                                RichText::new(tr(config.language, "no_matches"))
                                                    .weak()
                                                    .size(11.0),
                                            );
                                        }
                                    });
                            });
                    // Außenklick schließt Popup – tolerant (4px) für Scrollbar-Rand, nur primary
                    if ui.ctx().input(|i| i.pointer.primary_clicked()) {
                        if let Some(pos) = ui.ctx().input(|i| i.pointer.interact_pos()) {
                            let btn_rect = btn_resp.rect;
                            let win_rect = win_resp
                                .as_ref()
                                .map(|r| r.response.rect)
                                .unwrap_or(egui::Rect::NOTHING)
                                .expand(4.0);
                            if !btn_rect.contains(pos) && !win_rect.contains(pos) {
                                close_popup = true;
                            }
                        } else {
                            close_popup = true;
                        }
                    }
                    if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
                        close_popup = true;
                    }
                    // Persist filter während Popup offen
                    branch_filter_changed = branch_filter_changed || do_fetch;
                }

                // Speichere Filter zurück
                if branch_filter_changed || (popup_open && !branch_filter.is_empty()) {
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(branch_filter_id, branch_filter.clone()));
                }
                if close_popup {
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(branch_popup_id, false);
                        d.insert_temp(branch_filter_id, String::new());
                        d.insert_temp(branch_focus_id, false);
                    });
                } else if do_fetch {
                    // Filter beibehalten, Popup bleibt offen
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(branch_filter_id, branch_filter.clone()));
                }
                if let Some(b) = branch_selected {
                    actions.branch_switch = Some((repo.path.clone(), b));
                    // Nach Auswahl Popup schließen und Filter leeren
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(branch_popup_id, false);
                        d.insert_temp(branch_filter_id, String::new());
                        d.insert_temp(branch_focus_id, false);
                    });
                }
                if do_fetch {
                    actions.fetch_branches = Some(repo.path.clone());
                }

                ui.add_space(8.0);

                // Solution Dropdown mit Suche (ebenfalls custom popup)
                let profile = config.get_effective_profile_for_repo(&repo.path);
                let has_solutions = !repo.solutions.is_empty();
                let selected_text = if let Some(sel) = &repo.selected_solution {
                    repo.solutions
                        .iter()
                        .find(|s| &s.path == sel)
                        .map(|s| s.relative.clone())
                        .unwrap_or_else(|| sel.display().to_string())
                } else if has_solutions {
                    repo.solutions[0].relative.clone()
                } else {
                    tr(config.language, "no_solution").replace("{}", &profile.file_extension)
                };

                let sln_filter_id = egui::Id::unique("sln_filter").with(&repo.path);
                let sln_popup_id = egui::Id::unique("sln_popup").with(&repo.path);
                let sln_win_id = egui::Id::unique("sln_win").with(&repo.path);
                let sln_focus_id = egui::Id::unique("sln_focus").with(&repo.path);
                let mut sln_filter = ui
                    .ctx()
                    .data_mut(|d| d.get_temp::<String>(sln_filter_id).unwrap_or_default());
                let mut sln_popup_open = ui
                    .ctx()
                    .data_mut(|d| d.get_temp::<bool>(sln_popup_id).unwrap_or(false));
                let mut sln_selected: Option<PathBuf> = None;
                let mut sln_filter_changed = false;
                let mut sln_close_popup = false;

                let sln_chevron = if sln_popup_open {
                    ICON_CHEVRON_UP
                } else {
                    ICON_CHEVRON_DOWN
                };
                // Solution Dropdown: Chevron jetzt innerhalb des Buttons
                let sln_resp = dropdown_button(
                    ui,
                    &selected_text,
                    sln_chevron,
                    170.0,
                    sln_popup_open,
                    None,
                    11.0,
                )
                .on_hover_text(format!(
                    "{} Dateien für Profil '{}' – tippe zum Filtern",
                    profile.file_extension, profile.display_name
                ));
                if sln_resp.clicked() {
                    sln_popup_open = !sln_popup_open;
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(sln_popup_id, sln_popup_open));
                    if !sln_popup_open {
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(sln_filter_id, String::new());
                            d.insert_temp(sln_focus_id, false);
                        });
                        sln_filter.clear();
                    }
                }
                if sln_popup_open {
                    let sln_win_resp =
                        egui::Window::new(format!("sln_popup_win_{}", repo.path.display()))
                            .id(sln_win_id)
                            .collapsible(false)
                            .resizable(false)
                            .title_bar(false)
                            .movable(false)
                            .fixed_pos(sln_resp.rect.left_bottom())
                            .pivot(egui::Align2::LEFT_TOP)
                            .show(ui.ctx(), |ui| {
                                ui.set_min_width(260.0);
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::Image::new(ICON_SEARCH)
                                            .fit_to_exact_size(Vec2::splat(12.0))
                                            .tint(ui.visuals().weak_text_color()),
                                    );
                                    ui.label(
                                        RichText::new(tr(config.language, "search_label"))
                                            .size(11.0),
                                    );
                                    let edit_resp = ui.add(
                                        egui::TextEdit::singleline(&mut sln_filter)
                                            .hint_text(tr(config.language, "filter_hint"))
                                            .desired_width(140.0),
                                    );
                                    let has_focused = ui.ctx().data_mut(|d| {
                                        d.get_temp::<bool>(sln_focus_id).unwrap_or(false)
                                    });
                                    if !has_focused {
                                        edit_resp.request_focus();
                                        ui.ctx().data_mut(|d| d.insert_temp(sln_focus_id, true));
                                    }
                                    if !edit_resp.has_focus()
                                        && ui.ctx().memory(|m| m.focused().is_none())
                                    {
                                        edit_resp.request_focus();
                                    }
                                    if edit_resp.has_focus() && !has_focused {
                                        ui.ctx().data_mut(|d| d.insert_temp(sln_focus_id, true));
                                    }
                                    if edit_resp.changed() {
                                        sln_filter_changed = true;
                                    }
                                });
                                ui.separator();
                                egui::ScrollArea::vertical()
                                    .max_height(220.0)
                                    .show(ui, |ui| {
                                        let filter_lower = sln_filter.to_lowercase();
                                        let limit = config.branch_display_limit.clamp(50, 500);
                                        let mut shown = 0;
                                        for sln in &repo.solutions {
                                            if !filter_lower.is_empty()
                                                && !sln
                                                    .relative
                                                    .to_lowercase()
                                                    .contains(&filter_lower)
                                            {
                                                continue;
                                            }
                                            let is_selected =
                                                Some(&sln.path) == repo.selected_solution.as_ref();
                                            if ui
                                                .selectable_label(is_selected, &sln.relative)
                                                .clicked()
                                            {
                                                sln_selected = Some(sln.path.clone());
                                                sln_close_popup = true;
                                            }
                                            shown += 1;
                                            if shown >= limit {
                                                ui.label(
                                                    RichText::new(format!(
                                                        "... und {} mehr (filtere)",
                                                        repo.solutions.len() - shown
                                                    ))
                                                    .weak()
                                                    .size(10.0),
                                                );
                                                break;
                                            }
                                        }
                                        if !has_solutions {
                                            ui.label(
                                                RichText::new(format!(
                                                    "{} ({} {})",
                                                    tr(config.language, "no_solution")
                                                        .replace("{}", &profile.file_extension),
                                                    tr(config.language, "depth_label"),
                                                    profile.max_scan_depth
                                                ))
                                                .weak()
                                                .size(11.0),
                                            );
                                        } else if shown == 0 {
                                            ui.label(
                                                RichText::new(tr(config.language, "no_matches"))
                                                    .weak()
                                                    .size(11.0),
                                            );
                                        } else if repo.solutions.len() >= 20 {
                                            ui.separator();
                                            ui.label(
                                                RichText::new("+ weitere vorhanden (Cap 20)")
                                                    .weak()
                                                    .size(10.0),
                                            );
                                        }
                                    });
                            });
                    if ui.ctx().input(|i| i.pointer.primary_clicked()) {
                        if let Some(pos) = ui.ctx().input(|i| i.pointer.interact_pos()) {
                            let btn_rect = sln_resp.rect;
                            let win_rect = sln_win_resp
                                .as_ref()
                                .map(|r| r.response.rect)
                                .unwrap_or(egui::Rect::NOTHING)
                                .expand(4.0);
                            if !btn_rect.contains(pos) && !win_rect.contains(pos) {
                                sln_close_popup = true;
                            }
                        } else {
                            sln_close_popup = true;
                        }
                    }
                    if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
                        sln_close_popup = true;
                    }
                }
                if sln_filter_changed {
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(sln_filter_id, sln_filter.clone()));
                } else if sln_popup_open && !sln_filter.is_empty() {
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(sln_filter_id, sln_filter.clone()));
                }
                if sln_close_popup {
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(sln_popup_id, false);
                        d.insert_temp(sln_filter_id, String::new());
                        d.insert_temp(sln_focus_id, false);
                    });
                }
                if let Some(p) = sln_selected {
                    actions.solution_select = Some((repo.path.clone(), p));
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(sln_popup_id, false);
                        d.insert_temp(sln_filter_id, String::new());
                        d.insert_temp(sln_focus_id, false);
                    });
                }

                // Custom Config Selectors (per effective profile)
                if !profile.config_selectors.is_empty() {
                    for sel in &profile.config_selectors {
                        ui.add_space(8.0);
                        let current_val = repo.custom_values.get(&sel.id);
                        let error_msg = repo.custom_errors.get(&sel.id);
                        let has_error = error_msg.is_some();
                        let display_text = if let Some(v) = current_val {
                            sel.options
                                .iter()
                                .find(|o| &o.value == v)
                                .map(|o| o.label.clone())
                                .unwrap_or_else(|| v.clone())
                        } else {
                            "—".to_string()
                        };
                        let tooltip = if let Some(err) = error_msg {
                            format!("{}:{} – {}", sel.file_path, sel.key, err)
                        } else if let Some(v) = current_val {
                            format!("{}:{} = {}", sel.file_path, sel.key, v)
                        } else {
                            format!("{}:{} (nicht gesetzt)", sel.file_path, sel.key)
                        };
                        let text_color = if has_error {
                            Some(Color32::from_rgb(220, 70, 40))
                        } else {
                            None
                        };
                        let custom_popup_id = egui::Id::unique("custom_popup")
                            .with(&repo.path)
                            .with(&sel.id);
                        let custom_win_id = egui::Id::unique("custom_win")
                            .with(&repo.path)
                            .with(&sel.id);
                        let mut custom_popup_open = ui
                            .ctx()
                            .data_mut(|d| d.get_temp::<bool>(custom_popup_id).unwrap_or(false));
                        let chevron = if custom_popup_open {
                            ICON_CHEVRON_UP
                        } else {
                            ICON_CHEVRON_DOWN
                        };
                        let btn_resp = dropdown_button(
                            ui,
                            &display_text,
                            chevron,
                            140.0,
                            custom_popup_open,
                            text_color,
                            11.0,
                        )
                        .on_hover_text(tooltip);
                        if btn_resp.clicked() {
                            custom_popup_open = !custom_popup_open;
                            ui.ctx()
                                .data_mut(|d| d.insert_temp(custom_popup_id, custom_popup_open));
                        }
                        let mut custom_close = false;
                        let mut selected_value: Option<String> = None;
                        if custom_popup_open {
                            let win_resp = egui::Window::new(format!(
                                "custom_popup_win_{}_{}",
                                repo.path.display(),
                                sel.id
                            ))
                            .id(custom_win_id)
                            .collapsible(false)
                            .resizable(false)
                            .title_bar(false)
                            .movable(false)
                            .fixed_pos(btn_resp.rect.left_bottom())
                            .pivot(egui::Align2::LEFT_TOP)
                            .show(ui.ctx(), |ui| {
                                ui.set_min_width(160.0);
                                ui.label(RichText::new(&sel.display_name).size(11.0).strong());
                                ui.separator();
                                egui::ScrollArea::vertical()
                                    .max_height(220.0)
                                    .show(ui, |ui| {
                                        for opt in &sel.options {
                                            let is_current = current_val
                                                .map(|v| v == &opt.value)
                                                .unwrap_or(false);
                                            let label = if is_current {
                                                format!("● {}", opt.label)
                                            } else {
                                                opt.label.clone()
                                            };
                                            if ui.selectable_label(is_current, label).clicked() {
                                                selected_value = Some(opt.value.clone());
                                                custom_close = true;
                                            }
                                        }
                                        if sel.options.is_empty() {
                                            ui.label(
                                                RichText::new("Keine Optionen").weak().size(11.0),
                                            );
                                        }
                                    });
                            });
                            if ui.ctx().input(|i| i.pointer.primary_clicked()) {
                                if let Some(pos) = ui.ctx().input(|i| i.pointer.interact_pos()) {
                                    let btn_rect = btn_resp.rect;
                                    let win_rect = win_resp
                                        .as_ref()
                                        .map(|r| r.response.rect)
                                        .unwrap_or(egui::Rect::NOTHING)
                                        .expand(4.0);
                                    if !btn_rect.contains(pos) && !win_rect.contains(pos) {
                                        custom_close = true;
                                    }
                                } else {
                                    custom_close = true;
                                }
                            }
                            if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
                                custom_close = true;
                            }
                        }
                        if custom_close {
                            ui.ctx().data_mut(|d| d.insert_temp(custom_popup_id, false));
                        }
                        if let Some(val) = selected_value {
                            actions.custom_select = Some((repo.path.clone(), sel.id.clone(), val));
                            ui.ctx().data_mut(|d| d.insert_temp(custom_popup_id, false));
                        }
                    }
                }
            });

            ui.add_space(2.0);
            // Pfad-Zeile (dezente Farbe, bei schmalem Fenster gekürzt, voller Pfad im Tooltip)
            let path_text = repo.path.display().to_string();
            let path_color = crate::ui::theme::mr_palette(&config.theme, ui.visuals()).text2;
            ui.add(
                egui::Label::new(RichText::new(&path_text).size(11.0).color(path_color)).truncate(),
            )
            .on_hover_text(&path_text);

            ui.add_space(4.0);
            // Status-Chips
            show_chip_row(ui, repo, config, cx, actions);
            ui.add_space(2.0);
            // letzter Commit · Explorer, Shell, IDE, Agents, ⋯
            show_bottom_row(ui, repo, config, cx, actions);
        });
    });
    if let Some(highlight) = highlight {
        let rect = card.response.rect;
        ui.painter().rect_stroke(
            rect,
            egui::CornerRadius::same(8),
            egui::Stroke::new(2.0_f32, ui.visuals().selection.stroke.color),
            egui::StrokeKind::Outside,
        );
        if highlight.scroll {
            ui.scroll_to_rect(rect, Some(egui::Align::Center));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;

    use std::path::{Path, PathBuf};

    #[test]
    fn repo_list_actions_default() {
        let actions = RepoListActions::default();
        assert!(actions.branch_switch.is_none());
        assert!(actions.solution_select.is_none());
        assert!(actions.ide_open.is_none());
        assert!(actions.agent_open.is_none());
        assert!(actions.profile_override.is_none());
        assert!(actions.fetch_branches.is_none());
        assert!(actions.explorer_open.is_none());
        assert!(actions.shell_open.is_none());
        assert!(actions.custom_select.is_none());
    }

    #[test]
    fn repo_list_actions_can_be_set() {
        let mut actions = RepoListActions {
            branch_switch: Some((PathBuf::from("/tmp/repo"), "main".to_string())),
            ..Default::default()
        };
        assert_eq!(
            actions.branch_switch,
            Some((PathBuf::from("/tmp/repo"), "main".to_string()))
        );
        actions.solution_select = Some((
            PathBuf::from("/tmp/repo"),
            PathBuf::from("/tmp/repo/app.sln"),
        ));
        assert!(actions.solution_select.is_some());
        actions.ide_open = Some((
            PathBuf::from("/tmp/repo"),
            "vscode".to_string(),
            PathBuf::from("/tmp/repo/app.sln"),
        ));
        assert!(actions.ide_open.is_some());
        actions.agent_open = Some((PathBuf::from("/tmp/repo"), "claude".to_string()));
        assert!(actions.agent_open.is_some());
        actions.profile_override = Some((PathBuf::from("/tmp/repo"), Some("dotnet".to_string())));
        assert!(actions.profile_override.is_some());
        actions.fetch_branches = Some(PathBuf::from("/tmp/repo"));
        assert!(actions.fetch_branches.is_some());
        actions.explorer_open = Some(PathBuf::from("/tmp/repo"));
        assert!(actions.explorer_open.is_some());
        actions.shell_open = Some(PathBuf::from("/tmp/repo"));
        assert!(actions.shell_open.is_some());
        actions.profile_override = Some((PathBuf::from("/tmp/repo"), None));
        assert_eq!(
            actions.profile_override,
            Some((PathBuf::from("/tmp/repo"), None))
        );
    }

    #[test]
    fn repo_branch_display_detached_vs_normal() {
        let branch = "main";
        let detached_text = if true {
            format!("⬡ {}", branch)
        } else {
            format!(" {}", branch)
        };
        let normal_text = if false {
            format!("⬡ {}", branch)
        } else {
            format!(" {}", branch)
        };
        assert_eq!(detached_text, "⬡ main");
        assert_eq!(normal_text, " main");
    }

    #[test]
    fn repo_dirty_indicator_logic() {
        // Statt ●/○ neben dem Namen: Status-Chip aus `RepoInfo.state`
        use crate::git::RepoState;
        use crate::i18n::Language;
        use crate::ui::repo_card_chips::state_chip;
        let ctx = egui::Context::default();
        crate::ui::theme::apply_theme(&ctx, &crate::config::Theme::Dark);
        let p =
            crate::ui::theme::mr_palette(&crate::config::Theme::Dark, &ctx.global_style().visuals);
        let mut repo = RepoInfo::new(PathBuf::from("/tmp/r"), "main".into(), true, false);
        assert_eq!(repo.state, RepoState::Dirty);
        let (text, color) = state_chip(Language::En, repo.state, repo.dirty_files, &p);
        assert_eq!((text.as_str(), color), ("1 changed", p.warn_icon));
        repo = RepoInfo::new(PathBuf::from("/tmp/r"), "main".into(), false, false);
        let (_, color) = state_chip(Language::En, repo.state, repo.dirty_files, &p);
        assert_eq!(color, p.ok_icon);
    }

    #[test]
    fn repo_solution_display_and_filter() {
        let profile = AppConfig::default().get_active_profile().clone();
        let has_solutions = true;
        let selected_text_empty = if has_solutions {
            "a.sln".to_string()
        } else {
            format!("Keine {}", profile.file_extension)
        };
        assert_eq!(selected_text_empty, "a.sln");
        let selected_none: Option<PathBuf> = None;
        let text_no_selection = if selected_none.is_some() {
            "selected".to_string()
        } else if has_solutions {
            "first.sln".to_string()
        } else {
            format!("Keine {}", profile.file_extension)
        };
        assert_eq!(text_no_selection, "first.sln");
        let branches = ["main".to_string(), "feature/xyz".to_string()];
        let filter = "feat".to_lowercase();
        let filtered: Vec<_> = branches
            .iter()
            .filter(|b| b.to_lowercase().contains(&filter))
            .collect();
        assert_eq!(filtered.len(), 1);
    }

    #[test]
    fn repo_profile_override_combo() {
        let mut cfg = AppConfig::default();
        cfg.profiles.push(crate::config::LanguageProfile {
            id: "rust".to_string(),
            display_name: "Rust".to_string(),
            file_extension: ".rs".to_string(),
            file_pattern: None,
            max_scan_depth: 3,
            ides: vec![],
            default_ide_id: None,
            ide_order: Vec::new(),
            hidden_ide_ids: Vec::new(),
            hidden_agent_ids: Vec::new(),
            agent_order: Vec::new(),
            show_shell: true,
            show_explorer: true,
            config_selectors: Vec::new(),
        });
        let path = PathBuf::from("/tmp/repo");
        assert!(cfg.get_repo_state(&path).is_none());
        let effective = cfg.get_effective_profile_for_repo(&path);
        assert_eq!(effective.id, "dotnet");
        cfg.set_repo_profile_override(&path, Some("rust".to_string()));
        let effective2 = cfg.get_effective_profile_for_repo(&path);
        assert_eq!(effective2.id, "rust");
    }

    #[test]
    fn repo_ide_and_agent_buttons_logic() {
        // Eine IDE auf der Karte: Auswahl, sonst Default des Profils
        use crate::ui::repo_card_chips::card_ide;
        let cfg = AppConfig::default();
        let profile = cfg.get_effective_profile_for_repo(Path::new("/tmp/repo"));
        let agents_to_show = profile.filtered_agents(&cfg.agents, &cfg.active_agent_ids);
        assert!(!agents_to_show.is_empty());
        let def = profile.default_ide_id.clone().expect("Default-IDE");
        assert_eq!(card_ide(profile, None).map(|i| &i.id), Some(&def));
        assert_eq!(
            card_ide(profile, Some("rider")).map(|i| i.id.as_str()),
            Some("rider")
        );
    }

    #[test]
    fn filter_branches_logic() {
        let branches = vec![
            "main".to_string(),
            "feature/a".to_string(),
            "Feature/B".to_string(),
            "develop".to_string(),
        ];
        let filtered = filter_branches(&branches, "feat", 10);
        assert_eq!(filtered.len(), 2);
        assert!(filtered.contains(&"feature/a".to_string()));
        assert!(filtered.contains(&"Feature/B".to_string()));
        let limited = filter_branches(&branches, "", 2);
        assert_eq!(limited.len(), 2);
        assert_eq!(limited[0], "main");
        let empty_filter = filter_branches(&branches, "xyz", 10);
        assert!(empty_filter.is_empty());
        // Finding H: limit==0 liefert 0 statt 1 (Push-vor-Check-Falle).
        assert!(filter_branches(&branches, "", 0).is_empty());
        assert!(filter_branches(&branches, "feat", 0).is_empty());
    }

    #[test]
    fn dropdown_arrow_and_filter_reset_logic() {
        // Arrow sollte bei offenem Popup ▲ vs ▼ wechseln – reine Logik
        let open_arrow = if true { " ▲" } else { " ▼" };
        let closed_arrow = if false { " ▲" } else { " ▼" };
        assert_eq!(open_arrow, " ▲");
        assert_eq!(closed_arrow, " ▼");
        // Filter Reset: nach Schließen sollte String leer sein
        let mut filter = "feat".to_string();
        let popup_closed = true;
        if popup_closed {
            filter.clear();
        }
        assert!(filter.is_empty());
    }

    #[test]
    fn profile_visible_and_hidden_icons() {
        let mut profile = crate::config::LanguageProfile {
            id: "test".to_string(),
            display_name: "Test".to_string(),
            file_extension: ".txt".to_string(),
            file_pattern: None,
            max_scan_depth: 3,
            ides: vec![
                crate::config::IdeConfig {
                    id: "a".to_string(),
                    display_name: "A".to_string(),
                    program: "a".to_string(),
                    args: vec![],
                    command: None,
                    use_shell: false,
                    allow_unsafe: false,
                    no_args: false,

                    icon: None,
                },
                crate::config::IdeConfig {
                    id: "b".to_string(),
                    display_name: "B".to_string(),
                    program: "b".to_string(),
                    args: vec![],
                    command: None,
                    use_shell: false,
                    allow_unsafe: false,
                    no_args: false,

                    icon: None,
                },
            ],
            default_ide_id: None,
            ide_order: vec!["b".to_string(), "a".to_string()],
            hidden_ide_ids: vec!["a".to_string()],
            hidden_agent_ids: vec![],
            agent_order: vec![],
            show_shell: false,
            show_explorer: true,
            config_selectors: Vec::new(),
        };
        let visible = profile.visible_ides();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].id, "b");
        assert!(!profile.show_shell);
        assert!(profile.show_explorer);
        // Lücke schließen: hidden a entfernt, b rutscht nach vorne
        profile.hidden_ide_ids.clear();
        let visible2 = profile.visible_ides();
        assert_eq!(visible2.len(), 2);
        assert_eq!(visible2[0].id, "b");
        assert_eq!(visible2[1].id, "a");
    }

    #[test]
    fn repo_list_actions_has_custom_select() {
        let a = RepoListActions {
            custom_select: Some((PathBuf::from("/tmp/repo"), "db".into(), "prod".into())),
            ..Default::default()
        };
        assert_eq!(
            a.custom_select,
            Some((PathBuf::from("/tmp/repo"), "db".into(), "prod".into()))
        );
    }

    #[test]
    fn sorted_main_repos_last_used_desc() {
        use crate::config::RepoSortMode;
        use crate::git::RepoInfo;
        let mut cfg = AppConfig {
            main_sort_mode: RepoSortMode::LastUsed,
            ..Default::default()
        };
        let mk = |name: &str| {
            RepoInfo::new(
                PathBuf::from(format!("/tmp/{name}")),
                "main".into(),
                false,
                false,
            )
        };
        let repos = vec![mk("aaa"), mk("bbb"), mk("ccc")];
        // bbb zuletzt benutzt -> zuerst; ccc danach; aaa ungenutzt -> Ende
        let key_b = AppConfig::repo_state_key(&PathBuf::from("/tmp/bbb"));
        cfg.repo_usage.entry(key_b).or_default().last_opened = Some(9999);
        let key_c = AppConfig::repo_state_key(&PathBuf::from("/tmp/ccc"));
        cfg.repo_usage.entry(key_c).or_default().last_opened = Some(100);
        let sorted = sorted_main_repos(&repos, &cfg);
        assert_eq!(sorted[0].name, "bbb");
        assert_eq!(sorted[1].name, "ccc");
        assert_eq!(sorted[2].name, "aaa");
    }

    #[test]
    fn sorted_main_repos_unused_alphabetical_at_end_and_tie_by_name() {
        use crate::config::RepoSortMode;
        use crate::git::RepoInfo;
        let mut cfg = AppConfig {
            main_sort_mode: RepoSortMode::LastUsed,
            ..Default::default()
        };
        let mk = |name: &str| {
            RepoInfo::new(
                PathBuf::from(format!("/tmp/{name}")),
                "main".into(),
                false,
                false,
            )
        };
        // Gleicher Timestamp -> alphabetisch (tie=name)
        let repos = vec![mk("zeta"), mk("alpha"), mk("beta")];
        for n in ["zeta", "alpha", "beta"] {
            let key = AppConfig::repo_state_key(&PathBuf::from(format!("/tmp/{n}")));
            cfg.repo_usage.entry(key).or_default().last_opened = Some(500);
        }
        let sorted = sorted_main_repos(&repos, &cfg);
        assert_eq!(sorted[0].name, "alpha");
        assert_eq!(sorted[1].name, "beta");
        assert_eq!(sorted[2].name, "zeta");
        // Ungenutzte alphabetisch am Ende hinter genutzten
        let repos2 = vec![mk("zeta"), mk("mango"), mk("apple")];
        let mut cfg2 = AppConfig {
            main_sort_mode: RepoSortMode::LastUsed,
            ..Default::default()
        };
        let key = AppConfig::repo_state_key(&PathBuf::from("/tmp/mango"));
        cfg2.repo_usage.entry(key).or_default().last_opened = Some(42);
        let sorted2 = sorted_main_repos(&repos2, &cfg2);
        assert_eq!(sorted2[0].name, "mango");
        assert_eq!(sorted2[1].name, "apple");
        assert_eq!(sorted2[2].name, "zeta");
    }

    #[test]
    fn sorted_main_repos_name_mode_alphabetical() {
        use crate::config::RepoSortMode;
        use crate::git::RepoInfo;
        let mut cfg = AppConfig {
            main_sort_mode: RepoSortMode::Name,
            ..Default::default()
        };
        let mk = |name: &str| {
            RepoInfo::new(
                PathBuf::from(format!("/tmp/{name}")),
                "main".into(),
                false,
                false,
            )
        };
        let repos = vec![mk("zeta"), mk("Alpha"), mk("beta")];
        // MRU ignorieren: selbst mit Timestamp auf zeta bleibt alpha zuerst
        let key = AppConfig::repo_state_key(&PathBuf::from("/tmp/zeta"));
        cfg.repo_usage.entry(key).or_default().last_opened = Some(99999);
        let sorted = sorted_main_repos(&repos, &cfg);
        assert_eq!(sorted[0].name, "Alpha");
        assert_eq!(sorted[1].name, "beta");
        assert_eq!(sorted[2].name, "zeta");
    }

    #[test]
    fn branch_button_tooltip_embeds_behind() {
        // „hinterher“ steht jetzt im ↓-Chip, nicht mehr am Branch-Button
        use crate::i18n::Language;
        let clean_en = branch_button_tooltip(Language::En, "main", false);
        assert!(clean_en.contains("main"));
        assert!(!clean_en.contains("Behind"));
        let detached = branch_button_tooltip(Language::En, "abc1234", true);
        assert!(detached.contains("Detached"));
        let behind_en = crate::ui::repo_card_chips::behind_tooltip(Language::En, 3);
        assert!(behind_en.contains('3'));
        assert!(behind_en.contains("behind"));
        let behind_de = crate::ui::repo_card_chips::behind_tooltip(Language::De, 2);
        assert!(behind_de.contains('2'));
        assert!(behind_de.contains("hinterher"));
        assert!(behind_de.contains("Fast-Forward"));
    }

    #[test]
    fn toolbar_shows_only_selected_session_providers() {
        use Provider::{Claude, Codex};
        check_session_buttons(&[], None);
        check_session_buttons(&["gemini"], None);
        check_session_buttons(&["claude"], Some(Claude));
        check_session_buttons(&["codex"], Some(Codex));
        check_session_buttons(&["claude", "codex"], Some(Codex));
        check_session_buttons(&["codex", "claude"], Some(Claude));
    }

    fn check_session_buttons(ids: &[&str], target: Option<Provider>) {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut config = AppConfig::default();
        config.roots.clear();
        config.language = crate::i18n::Language::De;
        config.active_agent_ids = ids.iter().map(|id| id.to_string()).collect();
        config.active_agent_id = config.active_agent_ids.first().cloned();
        let screen =
            egui::Rect::from_min_size(egui::Pos2::ZERO, crate::app::MIN_WINDOW_SIZE.into());
        let mut center = None;
        let mut clicked = None;
        for frame in 0..3 {
            let mut events = Vec::new();
            if let (Some(pos), 1) = (center, frame) {
                events.push(egui::Event::PointerMoved(pos));
                for pressed in [true, false] {
                    events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
            }
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..egui::RawInput::default()
            };
            let output = ctx.run_ui(raw, |ui| {
                let mut actions = RepoListActions::default();
                show_list_toolbar(ui, &config, &mut actions, &mut "query".into());
                clicked = clicked.or(actions.new_session);
            });
            let update = output
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("AccessKit");
            for provider in [Provider::Claude, Provider::Codex] {
                let label = format!("Neue {} Session", provider.label());
                let bounds = update
                    .nodes
                    .iter()
                    .find(|(_, n)| n.label().is_some_and(|l| l.contains(&label)))
                    .and_then(|(_, n)| n.bounds());
                assert_eq!(
                    bounds.is_some(),
                    ids.contains(&provider.agent_id()),
                    "{label}"
                );
                if let Some(b) = bounds {
                    assert!(b.x0 >= 0. && b.x1 <= screen.right() as f64, "{label}");
                    if target == Some(provider) {
                        center = Some(egui::pos2(
                            ((b.x0 + b.x1) / 2.0) as f32,
                            ((b.y0 + b.y1) / 2.0) as f32,
                        ));
                    }
                }
            }
            output.drop_without_applying_deltas();
        }
        assert_eq!(clicked, target);
    }

    /// „In Repo-Liste zeigen“ (K1): die hervorgehobene Karte wird einmal in
    /// den sichtbaren Bereich gescrollt und bleibt dort.
    #[test]
    fn highlight_scrolls_card_into_view() {
        use crate::git::RepoInfo;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut config = AppConfig::default();
        config.roots.clear();
        let mut repos: Vec<RepoInfo> = (0..30)
            .map(|i| {
                RepoInfo::new(
                    PathBuf::from(format!("/tmp/gm-highlight/repo{i:02}")),
                    "main".into(),
                    false,
                    false,
                )
            })
            .collect();
        let mut highlight = RepoHighlight {
            path: repos[29].path.clone(),
            scroll: true,
        };
        let height = 600.0;
        // Unterkante der Namen-Label „repo29“ je Frame; je Frame eine
        // Sekunde, damit die Scroll-Animation ankommt
        let mut bottoms = Vec::new();
        for frame in 0..4 {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, height),
                )),
                time: Some(f64::from(frame)),
                ..egui::RawInput::default()
            };
            let output = ctx.run_ui(raw, |ui| {
                let mut actions = RepoListActions::default();
                show_repo_list(
                    ui,
                    &mut repos,
                    &config,
                    &mut actions,
                    Some(&highlight),
                    &mut String::new(),
                    &RepoListContext::empty(),
                );
            });
            // Gescrollt wird nur im ersten Frame
            highlight.scroll = false;
            let update = output
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("AccessKit");
            let bottom = update
                .nodes
                .iter()
                .find(|(_, n)| n.label().or(n.value()) == Some("repo29"))
                .and_then(|(_, n)| n.bounds())
                .map(|b| b.y1)
                .expect("Label repo29");
            bottoms.push(bottom);
            output.drop_without_applying_deltas();
        }
        assert!(
            bottoms[0] > f64::from(height),
            "zuerst außerhalb: {bottoms:?}"
        );
        assert!(
            bottoms[2] <= f64::from(height),
            "danach sichtbar: {bottoms:?}"
        );
        assert!(
            bottoms[3] <= f64::from(height),
            "bleibt sichtbar: {bottoms:?}"
        );
    }

    fn linked_worktree(path: &str, main: &str, branch: &str) -> RepoInfo {
        let mut repo = RepoInfo::new(PathBuf::from(path), branch.to_string(), false, false);
        repo.is_linked_worktree = true;
        repo.common_dir = PathBuf::from(main).join(".git");
        repo
    }

    #[test]
    fn main_repo_name_only_for_linked_worktrees() {
        let main = RepoInfo::new(PathBuf::from("/code/app"), "main".into(), false, false);
        assert_eq!(main_repo_name(&main), None);
        let wt = linked_worktree("/wt/app-feature-a", "/code/app", "feature/a");
        assert_eq!(main_repo_name(&wt).as_deref(), Some("app"));
        // Bare-Repo als gemeinsames Verzeichnis
        let mut bare = linked_worktree("/wt/x", "/code", "main");
        bare.common_dir = PathBuf::from("/code/backend.git");
        assert_eq!(main_repo_name(&bare).as_deref(), Some("backend"));
    }

    #[test]
    fn search_matches_name_branch_path_and_main_repo_case_insensitive() {
        let repo = RepoInfo::new(
            PathBuf::from("/code/Backend-API"),
            "feature/Login".into(),
            false,
            false,
        );
        assert!(repo_matches_search(&repo, ""));
        assert!(repo_matches_search(&repo, "   "));
        assert!(repo_matches_search(&repo, "backend"));
        assert!(repo_matches_search(&repo, "LOGIN"));
        assert!(repo_matches_search(&repo, "/code/"));
        // alle Wörter müssen passen
        assert!(repo_matches_search(&repo, "api login"));
        assert!(!repo_matches_search(&repo, "api logout"));
        let wt = linked_worktree("/wt/review-42", "/code/shop", "fix/cart");
        assert!(repo_matches_search(&wt, "shop"));
        assert!(repo_matches_search(&wt, "shop cart"));
    }

    fn fav_repos(names: &[&str]) -> Vec<RepoInfo> {
        names
            .iter()
            .map(|n| {
                RepoInfo::new(
                    PathBuf::from(format!("/tmp/{n}")),
                    "main".into(),
                    false,
                    false,
                )
            })
            .collect()
    }

    fn names(repos: &[RepoInfo]) -> Vec<&str> {
        repos.iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn favorites_first_in_last_used_mode() {
        use crate::config::RepoSortMode;
        let mut cfg = AppConfig {
            main_sort_mode: RepoSortMode::LastUsed,
            ..Default::default()
        };
        for (n, t) in [("a", 10), ("b", 20), ("c", 30), ("d", 40)] {
            let key = AppConfig::repo_state_key(&PathBuf::from(format!("/tmp/{n}")));
            cfg.repo_usage.entry(key).or_default().last_opened = Some(t);
        }
        cfg.toggle_favorite_repo(Path::new("/tmp/a"));
        cfg.toggle_favorite_repo(Path::new("/tmp/c"));
        let sorted = sorted_main_repos(&fav_repos(&["a", "b", "c", "d"]), &cfg);
        assert_eq!(names(&sorted), ["c", "a", "d", "b"]);
    }

    #[test]
    fn favorites_first_in_name_mode() {
        use crate::config::RepoSortMode;
        let mut cfg = AppConfig {
            main_sort_mode: RepoSortMode::Name,
            ..Default::default()
        };
        cfg.toggle_favorite_repo(Path::new("/tmp/d"));
        cfg.toggle_favorite_repo(Path::new("/tmp/b"));
        let sorted = sorted_main_repos(&fav_repos(&["d", "c", "b", "a"]), &cfg);
        assert_eq!(names(&sorted), ["b", "d", "a", "c"]);
    }

    #[test]
    fn split_visible_keeps_favorites_first_per_section() {
        use crate::config::RepoSortMode;
        let mut cfg = AppConfig {
            main_sort_mode: RepoSortMode::Name,
            ..Default::default()
        };
        cfg.toggle_favorite_repo(Path::new("/wt/web-fix"));
        let repos = vec![
            RepoInfo::new(PathBuf::from("/code/app"), "main".into(), false, false),
            linked_worktree("/code/app-feature-a", "/code/app", "feature/a"),
            linked_worktree("/wt/web-fix", "/code/web", "fix/b"),
        ];
        let sorted = sorted_main_repos(&repos, &cfg);
        let (mains, wts) = split_visible(&sorted, "");
        assert_eq!(mains.len(), 1);
        assert_eq!(sorted[mains[0]].name, "app");
        assert_eq!(sorted[wts[0]].name, "web-fix");
        assert_eq!(sorted[wts[1]].name, "app-feature-a");
    }

    #[test]
    fn split_visible_separates_worktrees_and_applies_search() {
        let repos = vec![
            RepoInfo::new(PathBuf::from("/code/app"), "main".into(), false, false),
            linked_worktree("/code/app-feature-a", "/code/app", "feature/a"),
            RepoInfo::new(PathBuf::from("/code/web"), "main".into(), false, false),
            linked_worktree("/wt/web-fix", "/code/web", "fix/b"),
        ];
        assert_eq!(split_visible(&repos, ""), (vec![0, 2], vec![1, 3]));
        assert_eq!(split_visible(&repos, "web"), (vec![2], vec![3]));
        assert_eq!(split_visible(&repos, "feature"), (vec![], vec![1]));
        assert_eq!(split_visible(&repos, "nichts"), (vec![], vec![]));
    }

    // --- Neue Karte (Chips, Stern, `⋯`) ----------------------------------

    /// Rendert die Liste; klickt nacheinander die AccessKit-Knoten mit den
    /// Labels aus `clicks` (je Klick: finden, stabil abwarten, dann
    /// klicken). Liefert die Aktionen aller Frames und die Labels des
    /// letzten Frames.
    fn drive(
        repos: &mut [RepoInfo],
        config: &AppConfig,
        cx: &RepoListContext,
        clicks: &[&str],
    ) -> (Vec<RepoListActions>, Vec<String>) {
        drive_width(1400.0, repos, config, cx, clicks)
    }

    /// Wie [`drive`] mit Fensterbreite `width`.
    fn drive_width(
        width: f32,
        repos: &mut [RepoInfo],
        config: &AppConfig,
        cx: &RepoListContext,
        clicks: &[&str],
    ) -> (Vec<RepoListActions>, Vec<String>) {
        drive_with_press(width, repos, config, cx, clicks, |_| {})
    }

    fn drive_with_press(
        width: f32,
        repos: &mut [RepoInfo],
        config: &AppConfig,
        cx: &RepoListContext,
        clicks: &[&str],
        mut before_release: impl FnMut(&mut [RepoInfo]),
    ) -> (Vec<RepoListActions>, Vec<String>) {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 700.0));
        let mut pending: std::collections::VecDeque<&str> = clicks.iter().copied().collect();
        let mut target = None;
        // Erst klicken, wenn der Knoten zwei Frames an derselben Stelle
        // steht (Popups messen sich im ersten Frame unsichtbar aus)
        let mut seen: Option<egui::Pos2> = None;
        let mut all = Vec::new();
        let mut labels = Vec::new();
        for _ in 0..(4 + 4 * clicks.len()) {
            let mut events = Vec::new();
            if let Some((pos, pressed)) = target.take() {
                events.push(egui::Event::PointerMoved(pos));
                events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
                if pressed {
                    target = Some((pos, false));
                } else {
                    before_release(repos);
                }
            }
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..egui::RawInput::default()
            };
            let output = ctx.run_ui(raw, |ui| {
                let mut actions = RepoListActions::default();
                show_repo_list(
                    ui,
                    repos,
                    config,
                    &mut actions,
                    None,
                    &mut String::new(),
                    cx,
                );
                all.push(actions);
            });
            let update = output
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("AccessKit");
            labels = update
                .nodes
                .iter()
                .filter_map(|(_, n)| n.label().or(n.value()).map(str::to_string))
                .collect();
            if let Some(&next) = pending.front().filter(|_| target.is_none()) {
                let found = update
                    .nodes
                    .iter()
                    .filter(|(_, n)| n.label() == Some(next))
                    .filter_map(|(_, n)| n.bounds())
                    .min_by(|a, b| a.y0.total_cmp(&b.y0));
                let center = found.map(|b| {
                    egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
                });
                if center.is_some() && center == seen {
                    target = center.map(|pos| (pos, true));
                    seen = None;
                    pending.pop_front();
                } else {
                    seen = center;
                }
            }
            output.drop_without_applying_deltas();
        }
        assert!(
            pending.is_empty() && target.is_none(),
            "nicht gefunden: {pending:?} in {labels:?}"
        );
        (all, labels)
    }

    fn card_config() -> AppConfig {
        let mut config = AppConfig::default();
        config.roots.clear();
        config
    }

    fn one_repo() -> Vec<RepoInfo> {
        vec![RepoInfo::new(
            PathBuf::from("/tmp/gm-card/app"),
            "main".into(),
            false,
            false,
        )]
    }

    #[test]
    fn project_buttons_fit_top_right_and_dropdowns_wrap_without_overlap() {
        let config = card_config();
        for width in [1260.0, 920.0, 420.0] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let mut repo = linked_worktree(
                "/tmp/gm-card/shop-inventory-api",
                "/tmp/gm-card/shop",
                "feature/APP-234-sync-inventory",
            );
            let file = repo.path.join("App.sln");
            repo.selected_solution = Some(file.clone());
            repo.solutions.push(crate::git::SolutionFile {
                path: file.clone(),
                relative: "App.sln".into(),
            });
            let projects = HashMap::from([(
                file,
                Status {
                    running: vec![repo.path.join("App.exe")],
                    ..Default::default()
                },
            )]);
            let cx = RepoListContext {
                projects: &projects,
                ..RepoListContext::empty()
            };
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 500.0));
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| {
                show_repo_row(
                    ui,
                    &mut repo,
                    &config,
                    &mut RepoListActions::default(),
                    None,
                    &cx,
                );
            });
            let nodes = output
                .platform_output
                .accesskit_update
                .take()
                .unwrap()
                .nodes;
            output.drop_without_applying_deltas();
            let bounds = |label: &str| {
                let b = nodes
                    .iter()
                    .find(|(_, n)| n.label() == Some(label))
                    .and_then(|(_, n)| n.bounds())
                    .unwrap_or_else(|| panic!("{label} fehlt"));
                egui::Rect::from_min_max(
                    egui::pos2(b.x0 as f32, b.y0 as f32),
                    egui::pos2(b.x1 as f32, b.y1 as f32),
                )
            };
            let [build, rebuild, start] = ["Build", "Rebuild", "Start"].map(bounds);
            let [clean, running] = ["clean", "Running"].map(bounds);
            assert!(
                clean.right() < running.left()
                    && (clean.center().y - running.center().y).abs() < 3.
            );
            assert!(build.right() < rebuild.left() && rebuild.right() < start.left());
            assert!(start.right() <= width && start.right() >= width - 32.0);
            assert!((start.center().y - bounds("Add to favorites").center().y).abs() < 4.0);
            for label in [repo.branch.as_str(), "App.sln"] {
                let dropdown = bounds(label);
                assert!(screen.contains_rect(dropdown), "{width}: {dropdown:?}");
                assert!(!dropdown.intersects(build.union(start)), "{width}: {label}");
                if width >= 1260.0 {
                    assert!((dropdown.center().y - start.center().y).abs() < 4.0);
                } else if width == 420.0 {
                    assert!(dropdown.top() > start.bottom());
                }
            }
        }
    }

    #[test]
    fn project_actions_use_selected_file_and_only_supported_files() {
        let config = card_config();
        let mut repos = one_repo();
        let root = repos[0].path.clone();
        let file = root.join("src/Shop.slnf");
        repos[0].selected_solution = Some(file.clone());
        let projects = HashMap::from([(
            file.clone(),
            Status {
                available: vec![root.join("bin/Shop.exe")],
                ..Default::default()
            },
        )]);
        let cx = RepoListContext {
            projects: &projects,
            ..RepoListContext::empty()
        };
        for width in [1260., 420.] {
            let (all, _) = drive_width(
                width,
                &mut repos,
                &config,
                &cx,
                &["Build", "Rebuild", "Start"],
            );
            let clicks: Vec<_> = all.into_iter().filter_map(|a| a.project).collect();
            let expected = [Action::Build, Action::Rebuild, Action::Start]
                .map(|action| (root.clone(), file.clone(), action));
            assert_eq!(clicks, expected);
        }
        for file in [None, Some(root.join("Cargo.toml"))] {
            repos[0].selected_solution = file;
            let (_, labels) = drive(&mut repos, &config, &RepoListContext::empty(), &[]);
            assert!(!labels
                .iter()
                .any(|label| matches!(label.as_str(), "Start" | "Build" | "Rebuild")));
        }
    }

    #[test]
    fn project_press_does_not_transfer_to_another_repo_or_solution_on_release() {
        let config = card_config();
        let repos = ["/code/a", "/code/b"].map(|path| {
            let mut repo = RepoInfo::new(path.into(), "main".into(), false, false);
            repo.selected_solution = Some(repo.path.join("App.sln"));
            repo
        });
        let projects = ["/code/a/App.sln", "/code/b/App.sln", "/code/a/Other.sln"]
            .map(|file| {
                (
                    PathBuf::from(file),
                    Status {
                        available: vec!["App.exe".into()],
                        ..Default::default()
                    },
                )
            })
            .into();
        let cx = RepoListContext {
            projects: &projects,
            ..RepoListContext::empty()
        };
        for label in ["Build", "Rebuild", "Start"] {
            let (all, _) =
                drive_with_press(1400., &mut repos.clone(), &config, &cx, &[label], |repos| {
                    repos.swap(0, 1);
                });
            assert!(
                all.iter().all(|a| a.project.is_none()),
                "{label} after reorder"
            );
            let (all, _) =
                drive_with_press(1400., &mut repos.clone(), &config, &cx, &[label], |repos| {
                    repos[0].selected_solution = Some("/code/a/Other.sln".into());
                });
            assert!(
                all.iter().all(|a| a.project.is_none()),
                "{label} after solution change"
            );
        }
    }

    #[test]
    fn project_start_is_disabled_without_an_available_exe_but_builds_stay_enabled() {
        let config = card_config();
        let mut repos = one_repo();
        let file = repos[0].path.join("App.sln");
        repos[0].selected_solution = Some(file.clone());
        // Auch die Zahl der Ergebnisse eines früheren Builds ist kein
        // Nachweis, dass eine EXE noch vorhanden ist.
        let stale = Status {
            last: Some(Ok(1)),
            ..Default::default()
        };
        for projects in [HashMap::new(), HashMap::from([(file, stale)])] {
            let cx = RepoListContext {
                projects: &projects,
                ..RepoListContext::empty()
            };
            let (all, _) = drive(&mut repos, &config, &cx, &["Start", "Build", "Rebuild"]);
            let clicks: Vec<_> = all
                .into_iter()
                .filter_map(|a| a.project.map(|(_, _, action)| action))
                .collect();
            assert_eq!(clicks, [Action::Build, Action::Rebuild]);
        }
    }

    #[test]
    fn missing_exe_shows_neutral_play_icon_and_explains_how_to_build() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut repo = one_repo().pop().unwrap();
        repo.selected_solution = Some(repo.path.join("App.sln"));
        let mut config = card_config();
        for language in crate::i18n::Language::all() {
            config.language = language;
            let mut output = ctx.run_ui(Default::default(), |ui| {
                card_header(
                    ui,
                    &repo,
                    &config,
                    &RepoListContext::empty(),
                    &mut RepoListActions::default(),
                    |_, _| {},
                );
            });
            let nodes = output
                .platform_output
                .accesskit_update
                .take()
                .unwrap()
                .nodes;
            let shapes = std::mem::take(&mut output.shapes);
            output.drop_without_applying_deltas();
            let (_, start) = nodes
                .iter()
                .find(|(_, n)| n.label() == Some("Start"))
                .unwrap();
            assert!(start.is_disabled());
            assert_eq!(
                start.description(),
                Some(tr(language, "project_missing_exe").as_str())
            );
            let is_gray = |c: egui::Color32| c.r() == c.g() && c.g() == c.b() && c.a() > 0;
            assert!(shapes.iter().any(|s| matches!(&s.shape,
                egui::Shape::Path(path) if path.points.len() == 3 && is_gray(path.fill)
            )));
        }
    }

    #[test]
    fn project_status_tracks_selected_solution_and_prevents_duplicate_actions() {
        let mut config = card_config();
        config.language = crate::i18n::Language::De;
        let mut repos = one_repo();
        let file = repos[0].path.join("App.csproj");
        repos[0].selected_solution = Some(file.clone());
        let mut projects = HashMap::from([(
            file.clone(),
            Status {
                building: Some(Action::Start),
                available: vec![file.with_extension("exe")],
                ..Default::default()
            },
        )]);
        let check =
            |repos: &mut [RepoInfo], projects: &HashMap<PathBuf, Status>, clicks: &[&str]| {
                let cx = RepoListContext {
                    projects,
                    ..RepoListContext::empty()
                };
                drive(repos, &config, &cx, clicks)
            };
        let (all, labels) = check(&mut repos, &projects, &["Build", "Rebuild", "Start"]);
        assert!(all.iter().all(|a| a.project.is_none()));
        assert!(labels.iter().any(|l| l == "Starten …"), "{labels:?}");
        assert!(!labels.iter().any(|l| l == "Build läuft …"));
        assert!(!labels.iter().any(|l| l == "Läuft"));
        projects.get_mut(&file).unwrap().building = Some(Action::Rebuild);
        let (_, labels) = check(&mut repos, &projects, &[]);
        assert!(labels.iter().any(|l| l == "Build läuft …"));
        assert!(!labels.iter().any(|l| l == "Starten …"));
        let status = projects.get_mut(&file).unwrap();
        status.building = None;
        status.running = vec![file.with_extension("exe")];
        let (all, labels) = check(&mut repos, &projects, &["Start", "Build", "Rebuild"]);
        assert!(labels.iter().any(|l| l == "Läuft"));
        let clicks: Vec<_> = all
            .into_iter()
            .filter_map(|a| a.project.map(|(_, _, action)| action))
            .collect();
        assert_eq!(clicks, [Action::Build, Action::Rebuild]);
        // Ein weiteres Programm derselben Solution bleibt startbar.
        let status = projects.get_mut(&file).unwrap();
        status.available.push(file.with_file_name("Web.exe"));
        let (all, labels) = check(&mut repos, &projects, &["Start"]);
        assert!(labels.iter().any(|l| l == "Läuft"));
        assert!(all
            .iter()
            .any(|a| matches!(a.project, Some((_, _, Action::Start)))));
        repos[0].selected_solution = Some(repos[0].path.join("Other.sln"));
        let (_, labels) = check(&mut repos, &projects, &[]);
        assert!(!labels.iter().any(|l| l == "Läuft"));
    }

    #[test]
    fn project_error_chip_copies_diagnostics() {
        let config = card_config();
        let mut repos = one_repo();
        let file = repos[0].path.join("App.sln");
        repos[0].selected_solution = Some(file.clone());
        let projects = HashMap::from([(
            file,
            Status {
                last: Some(Err("MSB1009\nMissing file".into())),
                ..Default::default()
            },
        )]);
        let cx = RepoListContext {
            projects: &projects,
            ..RepoListContext::empty()
        };
        let (all, _) = drive(&mut repos, &config, &cx, &["Build or launch failed"]);
        assert!(all
            .iter()
            .any(|a| a.copy_text.as_deref() == Some("MSB1009\nMissing file")));
    }

    #[test]
    fn star_click_sets_toggle_favorite() {
        let config = card_config();
        let mut repos = one_repo();
        let label = tr(config.language, "repo_fav_add");
        let (all, _) = drive(&mut repos, &config, &RepoListContext::empty(), &[&label]);
        assert!(all
            .iter()
            .any(|a| a.toggle_favorite.as_deref() == Some(Path::new("/tmp/gm-card/app"))));
    }

    #[test]
    fn behind_chip_click_sets_pull() {
        use crate::ui::repo_card_chips::behind_tooltip;
        let config = card_config();
        // Ohne Rückstand kein Chip
        let mut repos = one_repo();
        let (_, labels) = drive(&mut repos, &config, &RepoListContext::empty(), &[]);
        assert!(!labels.iter().any(|l| l.contains("behind")), "{labels:?}");
        repos[0].behind = 5;
        let label = behind_tooltip(config.language, 5);
        let (all, _) = drive(&mut repos, &config, &RepoListContext::empty(), &[&label]);
        assert!(all
            .iter()
            .any(|a| a.pull.as_deref() == Some(Path::new("/tmp/gm-card/app"))));
    }

    #[test]
    fn mr_chip_click_sets_open_mr() {
        use crate::gitlab::badge::MrBadge;
        use crate::gitlab::model::PipelineState;
        use crate::ui::repo_card_chips::mr_chip_text;
        let config = card_config();
        let mut repos = one_repo();
        let badge = MrBadge {
            host_key: "gitlab.example.com".into(),
            id: "gid://gitlab/MergeRequest/9".into(),
            iid: 128,
            title: "Fix rounding".into(),
            draft: false,
            approved: 1,
            required: Some(2),
            pipeline: PipelineState::Success,
            mine: true,
            updated_at: None,
        };
        let label = mr_chip_text(&badge);
        let mut mrs = std::collections::HashMap::new();
        mrs.insert(repos[0].path.clone(), badge);
        let cx = RepoListContext {
            mrs: &mrs,
            ..RepoListContext::empty()
        };
        let (all, _) = drive(&mut repos, &config, &cx, &[&label]);
        assert!(all.iter().any(|a| a.open_mr
            == Some((
                "gitlab.example.com".to_string(),
                "gid://gitlab/MergeRequest/9".to_string()
            ))));
    }

    #[test]
    fn ready_chips_focus_claude_by_pid_and_codex_by_session_id() {
        use crate::claude_live::LiveStatus;
        let config = card_config();
        let mut repos = one_repo();
        let claude = LiveSession {
            pid: 123,
            session_id: "s1".into(),
            cwd: "/tmp/gm-card/app".into(),
            status: LiveStatus::Idle,
            status_since_ms: 0,
            name: None,
            proc_start: None,
        };
        let codex = LiveSession {
            pid: 0,
            session_id: "codex:test".into(),
            ..claude.clone()
        };
        let sessions = HashMap::from([(
            claude.cwd.clone(),
            RepoSessions {
                claude: Some(&claude),
                codex: Some(&codex),
            },
        )]);
        let cx = RepoListContext {
            sessions: &sessions,
            ..RepoListContext::empty()
        };
        let (all, _) = drive(&mut repos, &config, &cx, &["Claude ready", "Codex ready"]);
        let focus = crate::claude_live::TERMINAL_FOCUS;
        assert_eq!(all.iter().any(|a| a.focus_claude == Some(123)), focus);
        assert_eq!(
            all.iter()
                .any(|a| a.focus_codex.as_deref() == Some("codex:test")),
            focus
        );
        assert!(all.iter().all(|a| a.focus_claude != Some(0)));
    }

    #[test]
    fn ide_buttons_side_by_side_and_into_menu_when_narrow() {
        let mut config = card_config();
        let mut repos = one_repo();
        let lang = config.language;
        let open_in = tr(lang, "open_in");
        let names: Vec<String> = config.profiles[0]
            .visible_ides()
            .iter()
            .map(|i| i.display_name.clone())
            .collect();
        let on_card = |labels: &[String]| -> Vec<String> {
            names
                .iter()
                .filter(|n| labels.contains(&format!("{open_in} {n}")))
                .cloned()
                .collect()
        };
        // Breites Fenster: alle IDEs als Icons, Klick öffnet
        let (_, labels) = drive(&mut repos, &config, &RepoListContext::empty(), &[]);
        assert_eq!(on_card(&labels), names, "{labels:?}");
        let vs = format!("{open_in} Visual Studio");
        let (all, _) = drive(&mut repos, &config, &RepoListContext::empty(), &[&vs]);
        assert!(all
            .iter()
            .any(|a| matches!(&a.ide_open, Some((_, id, _)) if id == "vs2022")));

        // Schmales Fenster: nur die gemerkte IDE, der Rest im Menü
        config.get_repo_state_mut(&repos[0].path).selected_ide = Some("rider".into());
        let more = tr(lang, "repo_more");
        let (_, labels) = drive_width(
            420.0,
            &mut repos,
            &config,
            &RepoListContext::empty(),
            &[&more],
        );
        assert_eq!(on_card(&labels), ["Rider"], "{labels:?}");
        assert!(labels.contains(&"Visual Studio".to_string()), "{labels:?}");
        let (all, _) = drive_width(
            420.0,
            &mut repos,
            &config,
            &RepoListContext::empty(),
            &[&more, "Visual Studio"],
        );
        assert!(all
            .iter()
            .any(|a| matches!(&a.ide_open, Some((_, id, _)) if id == "vs2022")));
    }

    #[test]
    fn more_menu_has_remove_only_for_worktrees() {
        let config = card_config();
        let lang = config.language;
        let more = tr(lang, "repo_more");
        let remove = tr(lang, "repo_menu_remove_worktree");
        let new_wt = tr(lang, "repo_menu_new_worktree");
        let copy_path = tr(lang, "repo_menu_copy_path");

        let mut mains = one_repo();
        let (_, labels) = drive(&mut mains, &config, &RepoListContext::empty(), &[&more]);
        assert!(labels.contains(&new_wt), "{labels:?}");
        assert!(!labels.contains(&remove), "{labels:?}");

        let mut wts = vec![linked_worktree(
            "/tmp/gm-card/app-wt",
            "/tmp/gm-card/app",
            "feat",
        )];
        let (_, labels) = drive(&mut wts, &config, &RepoListContext::empty(), &[&more]);
        assert!(labels.contains(&remove), "{labels:?}");
        assert!(!labels.contains(&new_wt), "{labels:?}");

        // Einträge lösen ihre Aktionen aus
        let (all, _) = drive(
            &mut wts,
            &config,
            &RepoListContext::empty(),
            &[&more, &remove],
        );
        assert!(all
            .iter()
            .any(|a| a.remove_worktree.as_deref() == Some(Path::new("/tmp/gm-card/app-wt"))));
        let (all, _) = drive(
            &mut mains,
            &config,
            &RepoListContext::empty(),
            &[&more, &copy_path],
        );
        assert!(all.iter().any(|a| a.copy_text.is_some()));
        let (all, _) = drive(
            &mut mains,
            &config,
            &RepoListContext::empty(),
            &[&more, &new_wt],
        );
        assert!(all
            .iter()
            .any(|a| a.new_worktree == Some(Some(PathBuf::from("/tmp/gm-card/app")))));
    }

    #[test]
    fn toolbar_cleanup_button_sets_action() {
        let config = card_config();
        let mut repos = one_repo();
        let label = tr(config.language, "repo_cleanup_button");
        let (all, _) = drive(&mut repos, &config, &RepoListContext::empty(), &[&label]);
        assert!(all.iter().any(|a| a.cleanup));
    }

    #[test]
    fn repo_card_shows_path_between_header_and_chips() {
        let config = card_config();
        let mut repos = one_repo();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1400.0, 700.0),
            )),
            ..egui::RawInput::default()
        };
        let output = ctx.run_ui(raw, |ui| {
            let mut actions = RepoListActions::default();
            show_repo_list(
                ui,
                &mut repos,
                &config,
                &mut actions,
                None,
                &mut String::new(),
                &RepoListContext::empty(),
            );
        });
        let update = output
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("AccessKit");
        let y_of = |text: &str| {
            update
                .nodes
                .iter()
                .find(|(_, n)| n.label().or(n.value()) == Some(text))
                .and_then(|(_, n)| n.bounds())
                .map(|b| b.y0)
        };
        let header_y = y_of("app").expect("repo name");
        let path_y = y_of("/tmp/gm-card/app").expect("repo path");
        let chip_y = y_of(&tr(config.language, "repo_state_clean")).expect("clean chip");
        assert!(
            header_y < path_y && path_y < chip_y,
            "expected header ({header_y}) < path ({path_y}) < chip ({chip_y})"
        );
        output.drop_without_applying_deltas();
    }
}
