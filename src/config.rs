use crate::i18n::Language;
use anyhow::{Context, Result};
use directories::ProjectDirs;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

// --- Default helpers ---
fn default_config_version() -> u32 {
    17
}
fn default_sort_mode() -> RepoSortMode {
    RepoSortMode::LastUsed
}
fn default_auto_fetch_interval() -> u64 {
    10
}

/// Sortierung der Haupt-Repo-Liste (Task 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RepoSortMode {
    Name,
    #[default]
    LastUsed,
}

impl RepoSortMode {
    pub fn all() -> Vec<RepoSortMode> {
        vec![RepoSortMode::LastUsed, RepoSortMode::Name]
    }
}
fn default_tray_max_display() -> usize {
    10
}

/// Tray-Icon-Stil: Dark = weißes Icon für dunkle Taskleiste (bisheriges
/// `icon_tray.png`), Light = dunkles Icon für helle Taskleiste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TrayIconTheme {
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrayIconConfig {
    /// Reihenfolge der Icons im Tray-Popup (IDs in Anzeigereihenfolge)
    #[serde(default)]
    pub icon_order: Vec<String>,
    /// Ausgeblendete Icons (IDs)
    #[serde(default)]
    pub hidden_icon_ids: Vec<String>,
    /// Maximale Anzahl angezeigter Repos im Popup (für MRU)
    #[serde(default = "default_tray_max_display")]
    pub max_display: usize,
    /// Tray-Icon-Stil (Dark/Light), Default Dark = bisheriges Verhalten.
    #[serde(default)]
    pub icon_theme: TrayIconTheme,
}

impl Default for TrayIconConfig {
    fn default() -> Self {
        Self {
            icon_order: Vec::new(),
            hidden_icon_ids: Vec::new(),
            max_display: default_tray_max_display(),
            icon_theme: TrayIconTheme::Dark,
        }
    }
}

// --- Merge Requests (v15) ---
fn default_glab_program() -> String {
    "glab".to_string()
}

/// Mockup K1: vorbelegt mit dem aktiven Standard-Agent (gleiche Quelle wie
/// `default_active_agents()`, also Claude Code).
fn default_after_checkout_last() -> AfterAction {
    default_active_agents()
        .into_iter()
        .next()
        .map_or(AfterAction::Nothing, AfterAction::Agent)
}

/// Liest einen Wert tolerant: Ein unbekannter Wert (JSON-Handedit oder eine
/// neuere Version nach Downgrade) fällt auf `fallback` zurück, statt das ganze
/// JSON ungültig zu machen – `load()` würde sonst die komplette Config verwerfen.
fn de_lenient<'de, D, T>(d: D, fallback: fn() -> T) -> std::result::Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(value).unwrap_or_else(|_| fallback()))
}

fn de_after_checkout_default<'de, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<AfterCheckoutPref, D::Error> {
    de_lenient(d, AfterCheckoutPref::default)
}

fn de_after_checkout_last<'de, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<AfterAction, D::Error> {
    de_lenient(d, default_after_checkout_last)
}

/// Zuordnung „SSH-/Remote-Host gehört zu glab-Host“ (E16), z. B. wenn der
/// SSH-Host vom Web-Host abweicht und glab ihn nicht als `ssh_host` kennt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct HostAlias {
    /// Host aus der Remote-URL (SSH- oder Remote-Host)
    pub from: String,
    /// glab-Host-Schlüssel (`host` oder `host:port`)
    pub to: String,
}

/// Was nach dem Auschecken eines MR-Branches geöffnet wird („Danach öffnen“, E5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AfterAction {
    /// KI-Agent mit dieser ID (`AgentProfile::id`)
    Agent(String),
    Shell,
    Explorer,
    Ide,
    Nothing,
}

/// Vorbelegung von „Danach öffnen“: zuletzt im Menü gewählt oder fest eingestellt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AfterCheckoutPref {
    #[default]
    LastUsed,
    Fixed(AfterAction),
}

/// Obergrenze für `MrConfig::approval_goal` (so viele Pips passen).
pub const MAX_APPROVAL_GOAL: u32 = 10;

/// Einstellungen der Merge-Request-Ansicht (v15). Fehlende Felder fallen
/// über `#[serde(default)]` einzeln auf `MrConfig::default()` zurück.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MrConfig {
    /// glab-Programm (Name im PATH oder voller Pfad)
    pub glab_program: String,
    /// Automatisches Neuladen in Minuten, 0 = aus, max. 60
    pub refresh_interval_min: u64,
    /// Startwert des Chips „Alle offenen“ (E13)
    pub show_uninvolved_default: bool,
    /// Approvals von Bots nicht mitzählen (Sortierung „Meine“, E11)
    pub ignore_bot_approvals: bool,
    /// Approvals für einen vollen Balken, wenn das Projekt keine
    /// Approval-Regel hat; 0 = aus, max. [`MAX_APPROVAL_GOAL`]
    pub approval_goal: u32,
    /// Auch MRs aus Projekten ohne lokalen Klon anzeigen (E1)
    pub include_nonlocal: bool,
    /// Abgewählte Projekte als `host/full/path` (E2), klein, sortiert, dedupliziert
    pub excluded_projects: Vec<String>,
    /// Manuell hinzugefügte GitLab-Hosts (`host` oder `host:port`, E16)
    pub extra_hosts: Vec<String>,
    pub host_aliases: Vec<HostAlias>,
    /// Ordner für Reviews (MRs von anderen); None → neben dem Basis-Klon
    pub review_root: Option<String>,
    #[serde(deserialize_with = "de_after_checkout_default")]
    pub after_checkout_default: AfterCheckoutPref,
    /// Zuletzt im Checkout-Menü gewählte Aktion. `Agent(id)` kann auf einen
    /// inzwischen gelöschten oder inaktiven Agent zeigen – das Checkout-Menü
    /// muss dann zurückfallen (z. B. erster aktiver Agent oder `Nothing`).
    /// Gilt ebenso für `after_checkout_default = Fixed(Agent(id))`.
    #[serde(deserialize_with = "de_after_checkout_last")]
    pub after_checkout_last: AfterAction,
    /// Windows-Benachrichtigung bei neuer Review-Anfrage, Erwähnung und
    /// neuen Kommentaren anderer
    pub notify: bool,
}

impl Default for MrConfig {
    fn default() -> Self {
        Self {
            glab_program: default_glab_program(),
            refresh_interval_min: 3,
            show_uninvolved_default: false,
            ignore_bot_approvals: true,
            approval_goal: 2,
            include_nonlocal: true,
            excluded_projects: Vec::new(),
            extra_hosts: Vec::new(),
            host_aliases: Vec::new(),
            review_root: None,
            after_checkout_default: AfterCheckoutPref::LastUsed,
            after_checkout_last: default_after_checkout_last(),
            notify: true,
        }
    }
}

impl MrConfig {
    /// Bereinigt Werte aus JSON-Handedit bzw. Einstellungs-Entwurf.
    /// Gibt `true` zurück, wenn sich etwas geändert hat (dann speichern).
    pub fn normalize(&mut self) -> bool {
        let before = self.clone();
        let program = self.glab_program.trim();
        self.glab_program = if program.is_empty() {
            default_glab_program()
        } else {
            program.to_string()
        };
        self.refresh_interval_min = self.refresh_interval_min.min(60);
        self.approval_goal = self.approval_goal.min(MAX_APPROVAL_GOAL);
        normalize_key_list(&mut self.excluded_projects);
        normalize_key_list(&mut self.extra_hosts);
        // Hosts case-insensitiv; bei doppeltem Schlüssel gewinnt der erste Eintrag
        // (stabile Sortierung, dedup behält das erste Element).
        for a in &mut self.host_aliases {
            a.from = a.from.trim().to_lowercase();
            a.to = a.to.trim().to_lowercase();
        }
        self.host_aliases
            .retain(|a| !a.from.is_empty() && !a.to.is_empty());
        self.host_aliases.sort_by(|a, b| a.from.cmp(&b.from));
        self.host_aliases.dedup_by(|a, b| a.from == b.from);
        // Pfad nur trimmen (Groß-/Kleinschreibung bleibt), leer = nicht gesetzt
        self.review_root = self
            .review_root
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(str::to_string);
        *self != before
    }

    /// Merkt die im Checkout-Menü gewählte „Danach öffnen“-Aktion als
    /// Vorbelegung fürs nächste Menü (K1). `true`, wenn sie sich geändert
    /// hat (dann speichern).
    pub fn remember_after_checkout(&mut self, action: &AfterAction) -> bool {
        if self.after_checkout_last == *action {
            return false;
        }
        self.after_checkout_last = action.clone();
        true
    }
}

/// Trimmen, kleinschreiben, leere entfernen, sortieren, deduplizieren.
fn normalize_key_list(list: &mut Vec<String>) {
    for s in list.iter_mut() {
        *s = s.trim().to_lowercase();
    }
    list.retain(|s| !s.is_empty());
    list.sort();
    list.dedup();
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RepoUsage {
    /// Unix timestamp wann zuletzt geöffnet (IDE/Explorer/Terminal/Agent)
    #[serde(default)]
    pub last_opened: Option<u64>,
    #[serde(default)]
    pub last_branch_switch: Option<u64>,
    #[serde(default)]
    pub last_config_change: Option<u64>,
    #[serde(default)]
    pub open_count: u32,
    #[serde(default)]
    pub branch_switch_count: u32,
    #[serde(default)]
    pub config_change_count: u32,
}
fn default_active_profile() -> String {
    "dotnet".to_string()
}
fn default_scan_depth() -> usize {
    3
}
fn default_language() -> Language {
    Language::En
}
fn default_branch_limit() -> usize {
    200
}
fn default_tray_branch_limit() -> usize {
    20
}

// --- Terminal ---
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum TerminalPreference {
    #[default]
    Auto,
    WindowsTerminal,
    Cmd,
    Powershell,
    Custom(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerminalConfig {
    #[serde(default)]
    pub preference: TerminalPreference,
    #[serde(default)]
    pub fallback: TerminalPreference,
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            preference: TerminalPreference::Auto,
            fallback: TerminalPreference::Cmd,
        }
    }
}

// --- Theme ---
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    Light,
    Dark,
    Nord,
    Dracula,
    Solarized,
}

impl Theme {
    pub fn display_name(&self) -> &'static str {
        match self {
            Theme::Light => "Light",
            Theme::Dark => "Dark",
            Theme::Nord => "Nord",
            Theme::Dracula => "Dracula",
            Theme::Solarized => "Solarized Light",
        }
    }

    pub fn all() -> Vec<Theme> {
        vec![
            Theme::Light,
            Theme::Dark,
            Theme::Nord,
            Theme::Dracula,
            Theme::Solarized,
        ]
    }
}

// --- IDE ---
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdeConfig {
    pub id: String,
    pub display_name: String,
    /// Programm ohne Pfad, z.B. "code", "devenv", "rider"
    #[serde(default)]
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Legacy: kompletter Command String mit Platzhaltern
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub use_shell: bool,
    #[serde(default)]
    pub allow_unsafe: bool,
    /// Wenn true: IDE ohne Argumente starten (nur cwd = repo_path)
    #[serde(default)]
    pub no_args: bool,
    /// Pfad zu Custom Icon im AppData/icons Verzeichnis (kopiert via FilePicker). None = Default Icon.
    #[serde(default)]
    pub icon: Option<String>,
}

impl IdeConfig {
    /// VS Code im Repo-Ordner: Standard-IDE neuer Profile und Rückfall der
    /// Repo-Karte für Profile ohne IDE.
    pub fn vscode() -> Self {
        Self {
            id: "vscode".to_string(),
            display_name: "VS Code".to_string(),
            program: "code".to_string(),
            args: vec![".".to_string()],
            command: None,
            use_shell: false,
            allow_unsafe: false,
            no_args: false,
            icon: None,
        }
    }

    pub fn effective_program(&self) -> String {
        if !self.program.is_empty() {
            self.program.clone()
        } else if let Some(cmd) = &self.command {
            // Fallback: nimm erstes Wort aus command
            cmd.split_whitespace().next().unwrap_or("code").to_string()
        } else {
            "code".to_string()
        }
    }
    pub fn effective_args(&self) -> Vec<String> {
        if self.no_args {
            return Vec::new();
        }
        if !self.args.is_empty() {
            self.args.clone()
        } else if let Some(cmd) = &self.command {
            // Parse rest nach erstem Wort
            let parts: Vec<String> = cmd.split_whitespace().map(|s| s.to_string()).collect();
            if parts.len() > 1 {
                parts[1..].to_vec()
            } else {
                vec!["{file}".to_string()]
            }
        } else {
            vec!["{file}".to_string()]
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_key_attr() -> String {
    "key".to_string()
}
fn default_val_attr() -> String {
    "value".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigOption {
    pub value: String,
    pub label: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum XmlSelectorKind {
    #[default]
    AddKeyValue,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigSelector {
    pub id: String,
    pub display_name: String,
    pub file_path: String,
    pub key: String,
    #[serde(default = "default_key_attr")]
    pub key_attribute: String,
    #[serde(default = "default_val_attr")]
    pub value_attribute: String,
    #[serde(default)]
    pub kind: XmlSelectorKind,
    pub options: Vec<ConfigOption>,
    #[serde(default)]
    pub allow_custom: bool,
}

// --- Language Profile ---
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LanguageProfile {
    pub id: String,
    pub display_name: String,
    /// z.B. ".sln" – wird normalisiert
    pub file_extension: String,
    #[serde(default)]
    pub file_pattern: Option<String>,
    #[serde(default = "default_scan_depth")]
    pub max_scan_depth: usize,
    pub ides: Vec<IdeConfig>,
    pub default_ide_id: Option<String>,
    /// Reihenfolge der IDE-Icons (IDs in Anzeigereihenfolge). Leer = natürliche ides Reihenfolge
    #[serde(default)]
    pub ide_order: Vec<String>,
    /// Ausgeblendete IDE Icons (IDs)
    #[serde(default)]
    pub hidden_ide_ids: Vec<String>,
    /// Ausgeblendete AI Agents pro Profil
    #[serde(default)]
    pub hidden_agent_ids: Vec<String>,
    /// Reihenfolge der AI Icons pro Profil
    #[serde(default)]
    pub agent_order: Vec<String>,
    #[serde(default = "default_true")]
    pub show_shell: bool,
    #[serde(default = "default_true")]
    pub show_explorer: bool,
    #[serde(default)]
    pub config_selectors: Vec<ConfigSelector>,
}

impl LanguageProfile {
    pub fn normalized_extension(&self) -> String {
        let mut ext = self.file_extension.trim().to_lowercase();
        if !ext.starts_with('.') {
            ext = format!(".{}", ext);
        }
        ext
    }
    pub fn matches_file(&self, path: &Path) -> bool {
        if let Some(pat) = &self.file_pattern {
            // Unterstütze mehrere Muster getrennt durch Komma, z.B. "pom.xml,build.gradle" oder "*.sln,*.csproj"
            for single_pat in pat.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
                if single_pat.contains('*') {
                    // Wildcard-Pattern: z.B. "*.sln" → Extension aus Pattern extrahieren, nicht aus self.file_extension
                    // "*" oder "*.*" → matcht jede Datei mit Extension bzw. jede Datei
                    if single_pat == "*" {
                        return true;
                    }
                    if single_pat == "*.*" {
                        if path.extension().is_some() {
                            return true;
                        } else {
                            continue;
                        }
                    }
                    if single_pat.starts_with("*.") {
                        // "*.sln" → ".sln"
                        let pattern_ext = single_pat[1..].trim().to_lowercase(); // ab "." inkl. Punkt
                        let mut pat_ext = pattern_ext;
                        if !pat_ext.starts_with('.') {
                            pat_ext = format!(".{}", pat_ext);
                        }
                        let file_ext = path
                            .extension()
                            .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
                            .unwrap_or_default();
                        if file_ext == pat_ext {
                            return true;
                        }
                    } else {
                        // Generisches Wildcard wie "*foo" oder "foo*": suffix/prefix check auf Dateiname (case-insensitiv)
                        let pat_lower = single_pat.to_lowercase();
                        let pat_clean = pat_lower.replace('*', "");
                        if pat_clean.is_empty() {
                            return true;
                        }
                        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                            let name_lower = name.to_lowercase();
                            // "*foo" → ends_with, "foo*" → starts_with, "*foo*" → contains
                            let starts_with_star = single_pat.starts_with('*');
                            let ends_with_star = single_pat.ends_with('*');
                            if starts_with_star && ends_with_star {
                                if name_lower.contains(&pat_clean) {
                                    return true;
                                }
                            } else if starts_with_star {
                                if name_lower.ends_with(&pat_clean) {
                                    return true;
                                }
                            } else if ends_with_star {
                                if name_lower.starts_with(&pat_clean) {
                                    return true;
                                }
                            } else if name_lower == pat_lower {
                                return true;
                            }
                        }
                    }
                } else {
                    // exakter Name wie "Cargo.toml"
                    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                        if name == single_pat {
                            return true;
                        }
                    }
                }
            }
            return false;
        }
        let ext = self.normalized_extension();
        path.extension()
            .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()) == ext)
            .unwrap_or(false)
    }

    pub fn visible_ides(&self) -> Vec<&IdeConfig> {
        let mut v: Vec<&IdeConfig> = self
            .ides
            .iter()
            .filter(|i| !self.hidden_ide_ids.contains(&i.id))
            .collect();
        if !self.ide_order.is_empty() {
            v.sort_by_key(|ide| {
                self.ide_order
                    .iter()
                    .position(|id| id == &ide.id)
                    .unwrap_or(usize::MAX)
            });
        } else if let Some(def) = &self.default_ide_id {
            v.sort_by_key(|ide| if &ide.id == def { 0 } else { 1 });
        }
        v
    }

    pub fn filtered_agents<'a>(
        &self,
        all_agents: &'a [crate::config::AgentProfile],
        active_ids: &[String],
    ) -> Vec<&'a crate::config::AgentProfile> {
        // Nur aktive und nicht hidden
        let mut v: Vec<&crate::config::AgentProfile> = all_agents
            .iter()
            .filter(|a| active_ids.contains(&a.id) && !self.hidden_agent_ids.contains(&a.id))
            .collect();
        if !self.agent_order.is_empty() {
            v.sort_by_key(|a| {
                self.agent_order
                    .iter()
                    .position(|id| id == &a.id)
                    .unwrap_or(usize::MAX)
            });
        } else {
            // behalte active_ids Reihenfolge
            v.sort_by_key(|a| {
                active_ids
                    .iter()
                    .position(|id| id == &a.id)
                    .unwrap_or(usize::MAX)
            });
        }
        v
    }
}

const DOTNET_SOLUTIONS: &str = "*.sln,*.slnf,*.slnx";

fn default_dotnet_profile() -> LanguageProfile {
    LanguageProfile {
        id: "dotnet".to_string(),
        display_name: ".NET".to_string(),
        file_extension: ".sln".to_string(),
        file_pattern: Some(DOTNET_SOLUTIONS.to_string()),
        max_scan_depth: 3,
        default_ide_id: Some("vs2022".to_string()),
        ides: vec![
            IdeConfig {
                id: "vs2022".to_string(),
                display_name: "Visual Studio".to_string(),
                program: "devenv".to_string(),
                args: vec!["{file}".to_string()],
                command: None,
                use_shell: false,
                allow_unsafe: false,
                no_args: false,
                icon: None,
            },
            IdeConfig::vscode(),
            IdeConfig {
                id: "rider".to_string(),
                display_name: "Rider".to_string(),
                program: "rider".to_string(),
                args: vec!["{file}".to_string()],
                command: None,
                use_shell: false,
                allow_unsafe: false,
                no_args: false,
                icon: None,
            },
        ],
        ide_order: Vec::new(),
        hidden_ide_ids: Vec::new(),
        hidden_agent_ids: Vec::new(),
        agent_order: Vec::new(),
        show_shell: true,
        show_explorer: true,
        config_selectors: Vec::new(),
    }
}

fn default_profiles() -> Vec<LanguageProfile> {
    // Nur .NET als Default – andere Profile machen laut Nutzer kein Sinn
    // Nutzer kann eigene Profile in den Einstellungen hinzufügen
    vec![default_dotnet_profile()]
}

// --- Agent ---
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AgentLaunchMode {
    #[default]
    Terminal,
    Detached,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentProfile {
    pub id: String,
    pub display_name: String,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub launch_mode: AgentLaunchMode,
    #[serde(default)]
    pub terminal_override: Option<TerminalPreference>,
    /// Pfad zu Custom Icon im AppData/icons Verzeichnis (kopiert via FilePicker). None = Default Icon.
    #[serde(default)]
    pub icon: Option<String>,
}

fn default_agents() -> Vec<AgentProfile> {
    vec![
        AgentProfile {
            id: "claude".to_string(),
            display_name: "Claude Code".to_string(),
            program: "claude".to_string(),
            args: vec![],
            command: None,
            launch_mode: AgentLaunchMode::Terminal,
            terminal_override: None,
            icon: None,
        },
        AgentProfile {
            id: "codex".to_string(),
            display_name: "Codex (OpenAI)".to_string(),
            program: "codex".to_string(),
            args: vec![],
            command: None,
            launch_mode: AgentLaunchMode::Terminal,
            terminal_override: None,
            icon: None,
        },
        AgentProfile {
            id: "gemini".to_string(),
            display_name: "Gemini CLI".to_string(),
            program: "gemini".to_string(),
            args: vec![],
            command: None,
            launch_mode: AgentLaunchMode::Terminal,
            terminal_override: None,
            icon: None,
        },
        AgentProfile {
            id: "copilot".to_string(),
            display_name: "Copilot CLI".to_string(),
            program: "copilot".to_string(),
            args: vec![],
            command: None,
            launch_mode: AgentLaunchMode::Terminal,
            terminal_override: None,
            icon: None,
        },
        AgentProfile {
            id: "cursor".to_string(),
            display_name: "Cursor Agent".to_string(),
            program: "cursor-agent".to_string(),
            args: vec![],
            command: None,
            launch_mode: AgentLaunchMode::Terminal,
            terminal_override: None,
            icon: None,
        },
        AgentProfile {
            id: "aider".to_string(),
            display_name: "Aider".to_string(),
            program: "aider".to_string(),
            args: vec![],
            command: None,
            launch_mode: AgentLaunchMode::Terminal,
            terminal_override: None,
            icon: None,
        },
    ]
}

fn default_active_agent() -> Option<String> {
    Some("claude".to_string())
}

fn default_active_agents() -> Vec<String> {
    vec!["claude".to_string()]
}

// --- Repo UI State ---
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RepoUiState {
    #[serde(default)]
    pub selected_solution: Option<PathBuf>,
    #[serde(default)]
    pub selected_ide: Option<String>,
    #[serde(default)]
    pub profile_override: Option<String>,
    /// Bevorzugte Solution (relativ zum Repo) beim Öffnen einer IDE aus
    /// der Claude-Sessions-Ansicht; gilt auch für Worktrees des Repos
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub favorite_solution: Option<PathBuf>,
    /// Bevorzugte ausführbare Datei je Solution, jeweils relativ zum Repo.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub startup_programs: HashMap<String, PathBuf>,
}

// --- AppConfig ---
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    /// Liste der Root-Pfade, in denen nach Repos gesucht wird
    pub roots: Vec<PathBuf>,
    /// Maximale Suchtiefe (1 = nur direkte Kinder, 2 = Kinder+Enkel, etc.)
    pub max_depth: usize,

    #[serde(default = "default_config_version")]
    pub config_version: u32,

    #[serde(default)]
    pub scripts: Vec<crate::scripts::Script>,

    #[serde(default = "default_active_profile")]
    pub active_profile_id: String,

    #[serde(default = "default_profiles")]
    pub profiles: Vec<LanguageProfile>,

    #[serde(default = "default_agents")]
    pub agents: Vec<AgentProfile>,

    #[serde(default = "default_active_agent")]
    pub active_agent_id: Option<String>, // deprecated, für Migration von v3

    #[serde(default)]
    pub active_agent_ids: Vec<String>,

    #[serde(default)]
    pub theme: Theme,

    #[serde(default)]
    pub terminal: TerminalConfig,

    #[serde(default)]
    pub repo_state: HashMap<String, RepoUiState>,

    #[serde(default = "default_language")]
    pub language: Language,

    #[serde(default = "default_branch_limit")]
    pub branch_display_limit: usize,

    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,

    #[serde(default = "default_true")]
    pub check_for_updates: bool,

    #[serde(default = "default_tray_branch_limit")]
    pub tray_branch_limit: usize,

    #[serde(default)]
    pub tray_icons: TrayIconConfig,

    #[serde(default)]
    pub repo_usage: HashMap<String, RepoUsage>,

    #[serde(default)]
    pub autostart: bool,

    #[serde(default = "default_sort_mode")]
    pub main_sort_mode: RepoSortMode,

    /// Auto-Fetch Intervall in Minuten (Task 5). 0 = aus. Default 10.
    #[serde(default = "default_auto_fetch_interval")]
    pub auto_fetch_interval_min: u64,

    /// Merge-Request-Einstellungen (v15). Ältere Versionen ignorieren das Feld
    /// und verwerfen es beim nächsten Speichern.
    #[serde(default)]
    pub merge_requests: MrConfig,

    /// Standard-Ordner für „Neuer Worktree“ aus der Repo-Liste; `None` =
    /// neben dem Basis-Repo. Ältere Versionen ignorieren das Feld.
    #[serde(default)]
    pub worktree_root: Option<String>,

    /// Standard-Ordner für neue Claude- und Codex-Sessions. Der bisherige
    /// Feldname bleibt für vorhandene Konfigurationen erhalten.
    #[serde(default)]
    pub claude_default_dir: Option<String>,

    /// Dateien, die beim Anlegen eines Worktrees und beim Start einer neuen
    /// Claude- oder Codex-Session im Ordner angelegt werden, falls sie dort fehlen
    /// (z. B. eine lokale `dev_config.xml`). Ältere Versionen ignorieren das
    /// Feld.
    #[serde(default)]
    pub folder_files: Vec<FolderFile>,

    /// Windows-Benachrichtigung, wenn eine Claude Session wartet oder fertig
    /// ist. Ältere Versionen ignorieren das Feld.
    #[serde(default = "default_true")]
    pub claude_notify: bool,

    /// Vollständiger Repo- oder Worktree-Pfad auf den Karten in AI Sessions.
    #[serde(default)]
    pub ai_full_paths: bool,

    /// Erstes passendes Ticket im Session-Titel oder Branch. Leer deaktiviert die Suche.
    #[serde(default = "default_ticket_regex")]
    pub work_week_ticket_regex: String,

    /// Favorisierte Repos/Worktrees (Schlüssel aus `repo_state_key`); stehen
    /// oben in ihrer Liste. Ältere Versionen ignorieren das Feld.
    #[serde(default)]
    pub favorite_repos: Vec<String>,

    /// Favorisierte Claude Sessions (Session-IDs). Ältere Versionen
    /// ignorieren das Feld.
    #[serde(default)]
    pub favorite_sessions: Vec<String>,
}

/// Eine eigene temporäre Datei im Zielordner verhindert Namenskonflikte
/// und erlaubt den atomaren Austausch auch auf einem anderen Laufwerk.
pub fn write_atomic(path: &Path, content: &[u8]) -> Result<()> {
    use std::io::Write;
    let parent = path.parent().context("Datei ohne übergeordneten Ordner")?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)
        .with_context(|| format!("Temporäre Datei in {} anlegen", parent.display()))?;
    tmp.write_all(content).context("Schreiben fehlgeschlagen")?;
    #[cfg(unix)]
    if let Ok(meta) = path.metadata() {
        tmp.as_file().set_permissions(meta.permissions())?;
    }
    tmp.as_file().sync_all().context("Sync fehlgeschlagen")?;
    tmp.persist(path)
        .with_context(|| format!("Konnte {} nicht ersetzen", path.display()))?;
    #[cfg(unix)]
    if let Ok(dir) = std::fs::File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}

/// Serialisierter Stand der Config ([`AppConfig::snapshot`]) mit laufender
/// Nummer.
pub struct ConfigSnapshot {
    seq: u64,
    json: String,
    icons: Vec<PathBuf>,
}

fn next_config_seq() -> u64 {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

#[derive(Default)]
struct SavedConfig {
    seq: u64,
    icons: Vec<PathBuf>,
}

/// Schreib-Thread und abschließendes Speichern teilen sich den letzten Stand.
/// Bis zur ersten erfolgreichen Speicherung bleiben Importe temporär.
#[derive(Default)]
pub struct ConfigSaveState {
    last: Mutex<SavedConfig>,
    pending_icons: Mutex<Vec<(u64, tempfile::TempPath)>>,
}

impl ConfigSaveState {
    pub fn new(config: &AppConfig) -> Self {
        Self {
            last: Mutex::new(SavedConfig {
                seq: 0,
                icons: config.icon_paths().map(Path::to_owned).collect(),
            }),
            ..Self::default()
        }
    }

    pub fn accept_icons(&self, imports: Vec<tempfile::TempPath>) {
        let mut pending = self.pending_icons.lock().unwrap_or_else(|e| e.into_inner());
        let seq = next_config_seq();
        pending.extend(imports.into_iter().map(|path| (seq, path)));
    }

    fn save_icons(&self, parent: &Path, last: &SavedConfig, snapshot: &ConfigSnapshot) {
        // Ein noch laufender älterer Stand darf neue Importe nicht verwerfen.
        // Die UI wartet beim Übernehmen eines Entwurfs auf keine Dateioperation.
        let imports = {
            let mut pending = self.pending_icons.lock().unwrap_or_else(|e| e.into_inner());
            let count = pending.partition_point(|(seq, _)| *seq < snapshot.seq);
            pending.drain(..count).collect::<Vec<_>>()
        };
        let used = |path: &Path| snapshot.icons.iter().any(|icon| same_icon(icon, path));
        for (_, path) in imports {
            if used(&path) {
                // keep entfernt unter Windows das temporäre Dateiattribut.
                if let Err(mut err) = path.keep() {
                    err.path.disable_cleanup(true);
                    eprintln!("Icon konnte nicht dauerhaft markiert werden: {err}");
                }
            }
        }
        if snapshot.icons != last.icons {
            let dir = parent.join("icons");
            for old in &last.icons {
                if old.parent() == Some(&dir) && !used(old) {
                    let _ = std::fs::remove_file(old);
                }
            }
        }
    }
}

fn same_icon(a: &Path, b: &Path) -> bool {
    a == b || (cfg!(windows) && AppConfig::repo_state_key(a) == AppConfig::repo_state_key(b))
}

impl ConfigSnapshot {
    /// Schreibt atomar (`*.tmp` → `rename`). Schreiber aus mehreren Threads
    /// laufen nacheinander, und ein älterer Stand überschreibt nie einen
    /// schon geschriebenen neueren.
    pub fn write(self, state: &ConfigSaveState) -> Result<()> {
        let path = AppConfig::config_path().context("Kein Config-Pfad ermittelbar")?;
        self.write_to(&path, state)
    }

    fn write_to(self, path: &Path, state: &ConfigSaveState) -> Result<()> {
        let mut last = state.last.lock().unwrap_or_else(|e| e.into_inner());
        if self.seq <= last.seq {
            return Ok(());
        }
        let parent = path.parent().context("Config ohne übergeordneten Ordner")?;
        std::fs::create_dir_all(parent).with_context(|| {
            format!(
                "Konnte Config-Verzeichnis nicht erstellen: {}",
                parent.display()
            )
        })?;
        write_atomic(path, self.json.as_bytes())?;
        state.save_icons(parent, &last, &self);
        last.seq = self.seq;
        last.icons = self.icons;
        Ok(())
    }
}

/// Eintrag einer Liste umschalten: entfernen, wenn vorhanden, sonst anhängen.
fn toggle_entry(items: &mut Vec<String>, item: String) {
    if let Some(i) = items.iter().position(|existing| *existing == item) {
        items.remove(i);
    } else {
        items.push(item);
    }
}

/// Windows-Pfade unterscheiden keine Groß-/Kleinschreibung: Schlüssel klein
/// schreiben, damit dasselbe Repo nicht unter zwei Schlüsseln liegt.
#[cfg(windows)]
fn lowercase_keys<T>(map: &mut HashMap<String, T>) {
    let mut normalized = HashMap::with_capacity(map.len());
    for (k, v) in map.drain() {
        normalized.entry(k.to_lowercase()).or_insert(v);
    }
    *map = normalized;
}

/// Icon-Pfad trimmen; eine leere Angabe heißt „kein Icon“.
fn trim_icon(icon: &mut Option<String>) {
    *icon = icon
        .take()
        .map(|path| path.trim().to_string())
        .filter(|path| !path.is_empty());
}

impl AppConfig {
    /// Standard-Ordner für neue Worktrees: getrimmt, einheitliche Trenner,
    /// nur absolut (ein relativer Pfad hinge vom Arbeitsordner ab).
    pub fn worktree_root_dir(&self) -> Option<PathBuf> {
        absolute_dir(self.worktree_root.as_deref())
    }

    /// Standard-Ordner für neue Sessions, wie `worktree_root_dir`.
    pub fn claude_default_dir_path(&self) -> Option<PathBuf> {
        absolute_dir(self.claude_default_dir.as_deref())
    }
}

/// Datei für neue Worktrees/Claude-Ordner: Pfad relativ zum Ordner und
/// Inhalt.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderFile {
    /// Relativ zum Ordner, z. B. `dev_config.xml` oder `config/local.json`
    pub path: String,
    pub content: String,
}

impl FolderFile {
    /// Ziel unter `dir`; `None` bei leerem, absolutem Pfad oder `..`
    /// (die Datei darf nicht außerhalb des Ordners landen).
    pub fn target(&self, dir: &Path) -> Option<PathBuf> {
        let rel = Path::new(self.path.trim());
        let mut out = dir.to_path_buf();
        let mut any = false;
        for c in rel.components() {
            match c {
                std::path::Component::Normal(part) => {
                    // Auch mitten im Pfad kann `push` unter Windows ein
                    // Laufwerkspräfix wie D: als neuen Pfadanfang deuten.
                    if cfg!(windows) && part.as_encoded_bytes().contains(&b':') {
                        return None;
                    }
                    out.push(part);
                    any = true;
                }
                std::path::Component::CurDir => {}
                _ => return None,
            }
        }
        any.then_some(out)
    }

    fn create_if_missing(&self, dir: &Path) -> std::io::Result<bool> {
        use std::io::{Error, ErrorKind, Write};

        let invalid = || Error::new(ErrorKind::InvalidInput, "ungültiger Pfad");
        let target = self.target(dir).ok_or_else(invalid)?;
        let parent = create_template_parent(dir, target.parent().ok_or_else(invalid)?)?;
        let target = parent.join(target.file_name().ok_or_else(invalid)?);
        if target.symlink_metadata().is_ok() {
            return Ok(false);
        }

        // Parallele Starts sollen nur die vollständige Vorlage sehen.
        // Die letzte Prüfung auf einen vorhandenen Namen übernimmt das Dateisystem.
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
        let mut tmp = builder.prefix(".template-").tempfile_in(parent)?;
        tmp.write_all(self.content.as_bytes())?;
        match tmp.into_temp_path().persist_noclobber(target) {
            Ok(()) => Ok(true),
            Err(e) if e.error.kind() == ErrorKind::AlreadyExists => Ok(false),
            Err(e) => Err(e.error),
        }
    }
}

/// Ergebnis von [`write_folder_files`].
#[derive(Debug, Default, PartialEq, Eq)]
pub struct FolderFilesResult {
    /// Angelegt (relative Pfade wie eingestellt)
    pub written: Vec<String>,
    /// `(pfad, fehler)`
    pub failed: Vec<(String, String)>,
}

/// Verzeichnislinks dürfen keine Vorlagen aus dem Arbeitsordner herausleiten.
/// Die Prüfung muss vor dem Anlegen des ersten fehlenden Unterordners erfolgen.
fn create_template_parent(dir: &Path, parent: &Path) -> std::io::Result<PathBuf> {
    let outside = || std::io::Error::other("Pfad außerhalb des Arbeitsordners");
    let relative = parent.strip_prefix(dir).map_err(|_| outside())?;
    let root = dir.canonicalize()?;
    let mut path = root.clone();
    for part in relative {
        path.push(part);
        if let Err(e) = std::fs::create_dir(&path) {
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(e);
            }
        }
        // Auch den von einer anderen Session erzeugten Ordner prüfen.
        path = path.canonicalize()?;
        if !path.starts_with(&root) {
            return Err(outside());
        }
    }
    Ok(path)
}

/// Legt jede Datei aus `files` unter `dir` an, die dort noch fehlt
/// (Unterordner werden erzeugt); bestehende Dateien bleiben unverändert.
pub fn write_folder_files(files: &[FolderFile], dir: &Path) -> FolderFilesResult {
    let mut result = FolderFilesResult::default();
    for file in files.iter().filter(|f| !f.path.trim().is_empty()) {
        let name = file.path.trim().to_string();
        match file.create_if_missing(dir) {
            Ok(true) => result.written.push(name),
            Ok(false) => {}
            Err(e) => result.failed.push((name, e.to_string())),
        }
    }
    result
}

/// Getrimmt, einheitliche Trenner, nur absolut.
pub fn absolute_dir(raw: Option<&str>) -> Option<PathBuf> {
    let dir: PathBuf = Path::new(raw?.trim()).components().collect();
    dir.is_absolute().then_some(dir)
}

impl Default for AppConfig {
    fn default() -> Self {
        let default_root = default_root_path();
        let roots = if let Some(p) = default_root {
            vec![p]
        } else {
            Vec::new()
        };
        Self {
            roots,
            max_depth: 2,
            config_version: default_config_version(),
            scripts: Vec::new(),
            active_profile_id: default_active_profile(),
            profiles: default_profiles(),
            agents: default_agents(),
            active_agent_id: default_active_agent(),
            active_agent_ids: default_active_agents(),
            theme: Theme::default(),
            terminal: TerminalConfig::default(),
            repo_state: HashMap::new(),
            language: default_language(),
            branch_display_limit: default_branch_limit(),
            minimize_to_tray: default_true(),
            check_for_updates: default_true(),
            tray_branch_limit: default_tray_branch_limit(),
            tray_icons: TrayIconConfig::default(),
            repo_usage: HashMap::new(),
            autostart: false,
            main_sort_mode: default_sort_mode(),
            auto_fetch_interval_min: default_auto_fetch_interval(),
            merge_requests: MrConfig::default(),
            worktree_root: None,
            claude_default_dir: None,
            folder_files: Vec::new(),
            claude_notify: default_true(),
            ai_full_paths: false,
            work_week_ticket_regex: default_ticket_regex(),
            favorite_repos: Vec::new(),
            favorite_sessions: Vec::new(),
        }
    }
}

pub fn default_ticket_regex() -> String {
    r"\b[A-Z][A-Z0-9]+-\d+\b".into()
}

fn default_root_path() -> Option<PathBuf> {
    if let Some(home) = dirs_home() {
        let candidates = [
            "repos",
            "source",
            "dev",
            "Development",
            "Projekte",
            "projects",
            "git",
        ];
        for c in candidates {
            let p = home.join(c);
            if p.is_dir() {
                return Some(p);
            }
        }
        if home.is_dir() {
            return Some(home);
        }
    }
    None
}

fn dirs_home() -> Option<PathBuf> {
    directories::UserDirs::new().map(|u| u.home_dir().to_path_buf())
}

impl AppConfig {
    /// Pfad der `config.json`; einmal ermittelt (die Einstellungen zeigen
    /// ihn je Frame).
    pub fn config_path() -> Option<PathBuf> {
        static PATH: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
        PATH.get_or_init(|| {
            ProjectDirs::from("com", "gitmanager", "gitmanager")
                .map(|dirs| dirs.config_dir().join("config.json"))
        })
        .clone()
    }

    pub fn legacy_config_path() -> Option<PathBuf> {
        ProjectDirs::from("com", "repomanager", "repomanager").map(|dirs| {
            let cfg_dir = dirs.config_dir();
            cfg_dir.join("config.json")
        })
    }

    pub fn icons_dir() -> Option<PathBuf> {
        Self::config_path().and_then(|p| p.parent().map(|d| d.join("icons")))
    }

    pub fn icon_paths(&self) -> impl Iterator<Item = &Path> {
        self.agents
            .iter()
            .filter_map(|a| a.icon.as_deref())
            .chain(
                self.profiles
                    .iter()
                    .flat_map(|p| &p.ides)
                    .filter_map(|ide| ide.icon.as_deref()),
            )
            .map(Path::new)
    }

    pub fn uses_icon(&self, path: &Path) -> bool {
        self.icon_paths().any(|icon| same_icon(icon, path))
    }

    pub fn copy_icon_to_storage(src: &Path) -> Result<tempfile::TempPath, String> {
        let dir = Self::icons_dir().ok_or_else(|| "Kein Config-Pfad ermittelbar".to_string())?;
        Self::copy_icon_into(src, &dir)
    }

    fn copy_icon_into(src: &Path, dir: &Path) -> Result<tempfile::TempPath, String> {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Icons-Verzeichnis erstellen fehlgeschlagen: {e}"))?;
        let ext = src
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("png")
            .to_lowercase();
        let allowed = ["svg", "png", "ico", "jpg", "jpeg"];
        if !allowed.contains(&ext.as_str()) {
            return Err(format!(
                "Ungültiges Icon-Format '.{}' – erlaubt: svg, png, ico, jpg",
                ext
            ));
        }
        use std::io::Read;
        const MAX_BYTES: u64 = 2 * 1024 * 1024;
        let mut input = std::fs::File::open(src)
            .map_err(|e| format!("Icon öffnen fehlgeschlagen: {e}"))?
            .take(MAX_BYTES + 1);
        let mut dest = tempfile::Builder::new()
            .prefix("icon-")
            .suffix(&format!(".{ext}"))
            .tempfile_in(dir)
            .map_err(|e| format!("Icon anlegen fehlgeschlagen: {e}"))?;
        let copied = std::io::copy(&mut input, &mut dest)
            .map_err(|e| format!("Icon kopieren fehlgeschlagen: {e}"))?;
        if copied > MAX_BYTES {
            return Err("Icon-Datei zu groß (max 2 MB)".to_string());
        }
        Ok(dest.into_temp_path())
    }

    /// Lädt die Config von Disk. Ist sie nicht lesbar (abgeschnitten, von
    /// Hand kaputt, von einer neueren Version), gelten die Defaults; die
    /// Datei bleibt als `config.json.bad` erhalten, denn das nächste
    /// Speichern überschreibt `config.json`. Der Fehlertext geht mit zurück.
    pub fn load() -> (Self, Option<String>) {
        match Self::try_load() {
            Ok(cfg) => (cfg, None),
            Err(e) => {
                eprintln!("Config laden fehlgeschlagen, nutze Default: {e:#}");
                let mut message = format!("{e:#}");
                if let Some(path) = Self::config_path().filter(|p| p.exists()) {
                    let backup = Self::free_backup_path(&path);
                    if std::fs::copy(&path, &backup).is_ok() {
                        message.push_str(&format!(" – {}", backup.display()));
                    }
                }
                (Self::default(), Some(message))
            }
        }
    }

    /// `config.json.bad`, bei vorhandener Datei `.bad.1`, `.bad.2` …: eine
    /// frühere Sicherung ist womöglich die einzige Kopie der Einstellungen.
    fn free_backup_path(path: &Path) -> PathBuf {
        let first = path.with_extension("json.bad");
        if !first.exists() {
            return first;
        }
        (1..100)
            .map(|n| path.with_extension(format!("json.bad.{n}")))
            .find(|p| !p.exists())
            .unwrap_or(first)
    }

    fn try_load() -> Result<Self> {
        let path = Self::config_path().context("Kein Config-Pfad ermittelbar")?;
        // Ohne eigene Datei die des Vorgängers (repomanager) übernehmen; sie
        // durchläuft Migration und Validierung wie jede andere und wird am
        // Ende unter dem neuen Pfad gespeichert.
        let legacy = if path.exists() {
            None
        } else {
            match Self::legacy_config_path().filter(|p| p.exists()) {
                Some(legacy) => Some(legacy),
                None => return Ok(Self::default()),
            }
        };
        let source = legacy.as_ref().unwrap_or(&path);
        let data = std::fs::read_to_string(source)
            .with_context(|| format!("Konnte Config nicht lesen: {}", source.display()))?;
        let mut cfg: Self = serde_json::from_str(&data).context("Config JSON ungültig")?;
        if legacy.is_some() {
            cfg.config_version = cfg.config_version.max(4);
        }
        // Gespeichert wird einmal am Ende, wenn Migration oder Clamps etwas
        // geändert haben (K1) – nicht nach jedem Schritt.
        let loaded_version = cfg.config_version;
        // Migration & Validierung
        if cfg.config_version < 2 {
            // Alte Config ohne Version → injiziere Defaults
            if cfg.profiles.is_empty() {
                cfg.profiles = default_profiles();
            }
            if cfg.agents.is_empty() {
                cfg.agents = default_agents();
            }
            if cfg.active_profile_id.is_empty() {
                cfg.active_profile_id = default_active_profile();
            }
            if cfg.active_agent_id.is_none() {
                cfg.active_agent_id = default_active_agent();
            }
            cfg.config_version = 2;
        }
        if cfg.config_version < 3 {
            // Neue Defaults seit v3: 7 Profile + 6 Agents – fehlende ergänzen
            let defaults = default_profiles();
            for dp in defaults {
                if !cfg.profiles.iter().any(|p| p.id == dp.id) {
                    cfg.profiles.push(dp);
                }
            }
            let default_agents_list = default_agents();
            for da in default_agents_list {
                if !cfg.agents.iter().any(|a| a.id == da.id) {
                    cfg.agents.push(da);
                }
            }
            cfg.config_version = 3;
        }
        if cfg.config_version < 4 {
            // v4: Nur noch .NET als Default-Profil. Die sechs zuvor automatisch
            // angelegten Presets entfallen (auch angepasste – bei Bedarf neu
            // anlegen), eigene Profile bleiben.
            let old_auto_ids = ["rust", "node", "python", "java", "go", "cpp"];
            cfg.profiles
                .retain(|p| !old_auto_ids.contains(&p.id.as_str()));
            // Migriere active_agent_id -> active_agent_ids
            if cfg.active_agent_ids.is_empty() {
                if let Some(old) = cfg.active_agent_id.clone() {
                    if !old.is_empty() && !cfg.active_agent_ids.contains(&old) {
                        cfg.active_agent_ids.push(old);
                    }
                }
                if cfg.active_agent_ids.is_empty() {
                    cfg.active_agent_ids = default_active_agents();
                }
            }
            // Theme ist via #[serde(default)] bereits Light falls fehlend
            cfg.config_version = 4;
        }
        if cfg.config_version < 5 {
            // v5: Language setting added (default En via serde), just bump version
            cfg.config_version = 5;
        }
        if cfg.config_version < 6 {
            // v6: vscode default "." + no_args flag + {repo} Warnung
            // (branch_display_limit: Clamp unten bei jedem Laden)
            // Migrate vscode args from {file} to "." if still default (auch mit Zusatzflags)
            for p in &mut cfg.profiles {
                for ide in &mut p.ides {
                    if ide.id == "vscode"
                        && !ide.no_args
                        && ide.args.first().map(|s| s == "{file}").unwrap_or(false)
                    {
                        if ide.args.len() == 1 {
                            ide.args = vec![".".to_string()];
                        } else {
                            ide.args[0] = ".".to_string();
                        }
                    }
                    // Historisch getrennte Flags synchronisieren nur einmalig für Migration
                    // (danach bleiben sie unabhängig – vermeidet ungewolltes allow_unsafe=true)
                    if ide.use_shell && !ide.allow_unsafe {
                        ide.allow_unsafe = true;
                    }
                    // {repo} bedeutete früher Datei, jetzt Repo-Root – warnen wenn noch genutzt
                    if ide.args.iter().any(|a| a.contains("{repo}")) {
                        eprintln!(
                            "Warnung: IDE '{}' nutzt {{repo}} – seit v6 bedeutet {{repo}} Repo-Root (früher Datei). Prüfe Args: {:?}",
                            ide.id, ide.args
                        );
                    }
                }
            }
            cfg.config_version = 6;
        }
        if cfg.config_version < 7 {
            // v7: Config-Selectors; normalisiert werden sie unten bei jedem Laden.
            cfg.config_version = 7;
        }
        if cfg.config_version < 8 {
            for ide in cfg.profiles.iter_mut().flat_map(|p| &mut p.ides) {
                trim_icon(&mut ide.icon);
            }
            for agent in &mut cfg.agents {
                trim_icon(&mut agent.icon);
            }
            cfg.config_version = 8;
        }
        if cfg.config_version < 9 {
            // v9: Tray-Einstellungen (Defaults via serde, Limit-Clamp unten)
            cfg.config_version = 9;
        }
        if cfg.config_version < 10 {
            // v10: TrayIconConfig introduced (icon_order, hidden_icon_ids, max_display)
            // Tray icons: fixed list for MVP ["vscode","vs2022","rider","folder","terminal","claude","codex","gemini","copilot","cursor","aider"]
            const DEFAULT_TRAY_ICONS: &[&str] = &[
                "vscode", "vs2022", "rider", "folder", "terminal", "claude", "codex", "gemini",
                "copilot", "cursor", "aider",
            ];
            // Fehlende Standard-Icons anhängen; unbekannte IDs bleiben
            // (vorwärtskompatibel). `max_display`, Dubletten, die Sortierung
            // der ausgeblendeten IDs und die Schlüssel von `repo_usage`
            // bereinigt die Validierung unten bei jedem Laden.
            for id in DEFAULT_TRAY_ICONS {
                if !cfg.tray_icons.icon_order.iter().any(|known| known == id) {
                    cfg.tray_icons.icon_order.push(id.to_string());
                }
            }
            cfg.config_version = 10;
        }
        if cfg.config_version < 11 {
            // v11: Autostart via Registry Run-Key (Windows), Default false via serde.
            // Kein Pfad-Schreiben hier — Registry-Sync erfolgt in app.rs (Save + Startup).
            cfg.config_version = 11;
        }
        if cfg.config_version < 12 {
            // v12: main_sort_mode eingeführt (Default LastUsed via serde).
            // Alte Configs ohne Feld erhalten automatisch LastUsed — hier nur Version bump.
            cfg.config_version = 12;
        }
        if cfg.config_version < 13 {
            // v13: auto_fetch_interval_min eingeführt (Default 10 via serde, 0=aus).
            // Alte Configs ohne Feld erhalten automatisch 10 — hier nur Version bump.
            // M5: auf 0..=120 clampen (UI-Slider-Range) — 0 bleibt "aus".
            cfg.auto_fetch_interval_min = cfg.auto_fetch_interval_min.min(120);
            cfg.config_version = 13;
        }
        if cfg.config_version < 14 {
            // v14: tray_icons.icon_theme eingeführt (Default Dark via serde).
            // Alte Configs ohne Feld erhalten automatisch Dark = bisheriges Weiß-Icon.
            cfg.config_version = 14;
        }
        if cfg.config_version < 15 {
            // v15: merge_requests (MrConfig) eingeführt (Defaults via serde).
            // Alte Configs ohne Feld erhalten automatisch die Defaults — hier nur Version bump.
            cfg.config_version = 15;
        }
        if cfg.config_version < 16 {
            // Nur das frühere Standardmuster erweitern, benutzerdefinierte
            // Filter wie "*.slnf" unverändert lassen.
            for profile in &mut cfg.profiles {
                if profile.id == "dotnet"
                    && profile.file_extension == ".sln"
                    && profile.file_pattern.as_deref() == Some("*.sln")
                {
                    profile.file_pattern = Some(DOTNET_SOLUTIONS.to_string());
                }
            }
            cfg.config_version = 16;
        }
        // v17: lokale Skriptkarten, bei älteren Konfigurationen leer.
        if cfg.config_version < 17 {
            cfg.config_version = 17;
        }
        // M5: auch laufende Configs clampen (JSON-Handedit mit 1000 o.ä.).
        // K1/K2/N2: alle numerischen Clamps gleich behandeln — bei tatsächlicher
        // Änderung einmalig speichern (statt drei Zwischen-Saves / stiller Clamps).
        let clamped_fetch = cfg.auto_fetch_interval_min.min(120);
        let clamped_branch = if cfg.branch_display_limit == 0 {
            default_branch_limit()
        } else {
            cfg.branch_display_limit.clamp(50, 500)
        };
        let clamped_tray = if cfg.tray_branch_limit == 0 {
            default_tray_branch_limit()
        } else {
            cfg.tray_branch_limit.clamp(5, 50)
        };
        let clamped_max = if cfg.tray_icons.max_display == 0 {
            default_tray_max_display()
        } else {
            cfg.tray_icons.max_display.clamp(5, 50)
        };
        // MR-Einstellungen normalisieren (Intervall, glab-Programm, Listen) — zählt mit.
        let mr_changed = cfg.merge_requests.normalize();
        let scripts_changed = crate::scripts::normalize_ids(&mut cfg.scripts);
        let clamp_changed = clamped_fetch != cfg.auto_fetch_interval_min
            || clamped_branch != cfg.branch_display_limit
            || clamped_tray != cfg.tray_branch_limit
            || clamped_max != cfg.tray_icons.max_display
            || mr_changed
            || scripts_changed;
        cfg.auto_fetch_interval_min = clamped_fetch;
        cfg.branch_display_limit = clamped_branch;
        cfg.tray_branch_limit = clamped_tray;
        cfg.tray_icons.max_display = clamped_max;
        if legacy.is_some() || cfg.config_version != loaded_version || clamp_changed {
            let _ = cfg.save(&ConfigSaveState::default());
        }
        cfg.tray_icons.hidden_icon_ids.sort();
        cfg.tray_icons.hidden_icon_ids.dedup();
        {
            let mut seen = std::collections::HashSet::new();
            cfg.tray_icons
                .icon_order
                .retain(|id| seen.insert(id.clone()));
        }
        if cfg.max_depth == 0 {
            cfg.max_depth = 2;
        }
        if cfg.max_depth > 10 {
            cfg.max_depth = 10;
        }
        cfg.roots.retain(|p| !p.as_os_str().is_empty());
        cfg.roots.sort();
        cfg.roots.dedup();

        // Schlüssel wie `repo_state_key` (verhindert doppelte Einträge)
        #[cfg(windows)]
        {
            lowercase_keys(&mut cfg.repo_state);
            lowercase_keys(&mut cfg.repo_usage);
        }

        // Ohne Profil ginge nichts (`get_active_profile`); auch `"profiles": []`
        // von Hand oder nach der v4-Bereinigung
        if cfg.profiles.is_empty() {
            cfg.profiles = default_profiles();
        }
        // Profile validieren
        for p in &mut cfg.profiles {
            p.file_extension = p.normalized_extension();
            // file_pattern normalisieren: trimme jedes Pattern, leere entfernen
            if let Some(pat) = p.file_pattern.clone() {
                let trimmed = pat
                    .split(',')
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(",");
                if trimmed.is_empty() {
                    p.file_pattern = None;
                } else {
                    p.file_pattern = Some(trimmed);
                }
            }
            if p.max_scan_depth == 0 {
                p.max_scan_depth = 3;
            }
            if p.max_scan_depth > 4 {
                p.max_scan_depth = 4;
            }
            p.id = p.id.trim().to_lowercase();
            if p.id.is_empty() {
                p.id = "custom".to_string();
            }
            // IDE Flags bleiben unabhängig (kein automatisches Sync mehr – vermeidet ungewolltes allow_unsafe=true).
            // Migration für alte Configs erfolgt einmalig im v6-Block oben.
            // Hinweis zu {repo} nur einmalig während Migration (oben), nicht bei jedem Laden – vermeidet Spam in Tests/Logs.
            // Default IDE validieren
            if let Some(def) = &p.default_ide_id {
                if !p.ides.iter().any(|i| &i.id == def) {
                    p.default_ide_id = p.ides.first().map(|i| i.id.clone());
                }
            } else {
                p.default_ide_id = p.ides.first().map(|i| i.id.clone());
            }
            // Icon-Einstellungen bereinigen (hidden/order nur für existierende IDs)
            let ide_ids: Vec<String> = p.ides.iter().map(|i| i.id.clone()).collect();
            p.hidden_ide_ids.retain(|id| ide_ids.contains(id));
            p.hidden_ide_ids.sort();
            p.hidden_ide_ids.dedup();
            p.ide_order.retain(|id| ide_ids.contains(id));
            // Deduplicate ide_order (first wins) – keine Sortierung, User-Reihenfolge erhalten
            {
                let mut seen = std::collections::HashSet::new();
                p.ide_order.retain(|id| seen.insert(id.clone()));
            }
            // Agent hidden/order – validiere gegen globale Agents (später nach Agents-Validierung, aber hier schon)
            // Wird nach Agents-Validierung nochmal gefiltert; hier nur Duplikate entfernen (Reihenfolge erhalten)
            p.hidden_agent_ids.sort();
            p.hidden_agent_ids.dedup();
            {
                let mut seen = std::collections::HashSet::new();
                p.agent_order.retain(|id| seen.insert(id.clone()));
            }
            // Config selectors normalisieren (analog file_extension etc.)
            for sel in &mut p.config_selectors {
                sel.id = sel.id.trim().to_lowercase().replace(' ', "_");
                sel.file_path = sel.file_path.trim().to_string();
                sel.key = sel.key.trim().to_string();
                if sel.key_attribute.trim().is_empty() {
                    sel.key_attribute = "key".to_string();
                }
                if sel.value_attribute.trim().is_empty() {
                    sel.value_attribute = "value".to_string();
                }
                sel.options.retain(|o| !o.value.trim().is_empty());
            }
        }
        // Duplikate bei Profilen entfernen (letztes gewinnt)
        {
            let mut seen = std::collections::HashSet::new();
            let mut deduped = Vec::new();
            for p in cfg.profiles.into_iter().rev() {
                if seen.insert(p.id.clone()) {
                    deduped.push(p);
                }
            }
            deduped.reverse();
            cfg.profiles = deduped;
        }
        // Aktives Profil validieren
        if !cfg.profiles.iter().any(|p| p.id == cfg.active_profile_id) {
            cfg.active_profile_id = cfg
                .profiles
                .first()
                .map(|p| p.id.clone())
                .unwrap_or_else(default_active_profile);
        }
        // Agents validieren
        if cfg.agents.is_empty() {
            cfg.agents = default_agents();
        }
        cfg.normalize_active_agents();
        // Per-Profil hidden_agent_ids / agent_order gegen tatsächliche Agents validieren
        let valid_agent_ids: Vec<String> = cfg.agents.iter().map(|a| a.id.clone()).collect();
        for p in &mut cfg.profiles {
            p.hidden_agent_ids.retain(|id| valid_agent_ids.contains(id));
            p.agent_order.retain(|id| valid_agent_ids.contains(id));
        }
        Ok(cfg)
    }

    /// Aktueller Stand zum Schreiben, auch aus einem anderen Thread.
    pub fn snapshot(&self) -> Result<ConfigSnapshot> {
        let json =
            serde_json::to_string_pretty(self).context("Config serialisieren fehlgeschlagen")?;
        let seq = next_config_seq();
        let icons = self.icon_paths().map(Path::to_owned).collect();
        Ok(ConfigSnapshot { seq, json, icons })
    }

    /// Schreibt die Config sofort (blockiert für Schreiben und fsync). Im
    /// UI-Thread nur beim Beenden; sonst über `snapshot` in einem Thread.
    pub fn save(&self, state: &ConfigSaveState) -> Result<()> {
        self.snapshot()?.write(state)
    }

    pub fn add_root(&mut self, path: PathBuf) {
        if !self.roots.contains(&path) {
            self.roots.push(path);
            self.roots.sort();
        }
    }

    pub fn remove_root(&mut self, path: &Path) {
        self.roots.retain(|p| p != path);
    }

    pub fn get_active_profile(&self) -> &LanguageProfile {
        self.profiles
            .iter()
            .find(|p| p.id == self.active_profile_id)
            .or_else(|| self.profiles.first())
            .expect("mindestens ein Profil vorhanden")
    }

    pub fn get_profile(&self, id: &str) -> Option<&LanguageProfile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    fn normalize_active_agents(&mut self) {
        // „Alle deaktivieren“ muss auch nach dem Neustart erhalten bleiben.
        // Alte Konfigurationen enthalten nur die einzelne Agenten-ID.
        if self.active_agent_ids.is_empty() {
            let Some(old) = self.active_agent_id.take() else {
                return;
            };
            self.active_agent_ids.push(old);
        }
        self.active_agent_ids
            .retain(|id| self.agents.iter().any(|a| &a.id == id));
        if self.active_agent_ids.is_empty() {
            if let Some(first) = self.agents.first() {
                self.active_agent_ids.push(first.id.clone());
            }
        }
        self.active_agent_id = self.active_agent_ids.first().cloned();
    }

    pub fn get_active_agent(&self) -> Option<&AgentProfile> {
        // Bevorzugt active_agent_ids[0], Fallback auf deprecated active_agent_id
        if !self.active_agent_ids.is_empty() {
            let id = &self.active_agent_ids[0];
            if let Some(a) = self.agents.iter().find(|a| &a.id == id) {
                return Some(a);
            }
        }
        if let Some(id) = &self.active_agent_id {
            if let Some(a) = self.agents.iter().find(|a| &a.id == id) {
                return Some(a);
            }
        }
        self.agents.first()
    }

    pub fn get_active_agents(&self) -> Vec<&AgentProfile> {
        if !self.active_agent_ids.is_empty() {
            self.active_agent_ids
                .iter()
                .filter_map(|id| self.agents.iter().find(|a| &a.id == id))
                .collect()
        } else if let Some(id) = &self.active_agent_id {
            if let Some(a) = self.agents.iter().find(|a| &a.id == id) {
                return vec![a];
            }
            vec![]
        } else {
            vec![]
        }
    }

    pub fn is_agent_active(&self, agent_id: &str) -> bool {
        if !self.active_agent_ids.is_empty() {
            self.active_agent_ids.iter().any(|id| id == agent_id)
        } else if let Some(old) = &self.active_agent_id {
            old == agent_id
        } else {
            false
        }
    }

    pub fn toggle_agent_active(&mut self, agent_id: &str) {
        if self.is_agent_active(agent_id) {
            // Eine leere Liste ist erlaubt: dann zeigt die UI keinen Agent-Button
            self.active_agent_ids.retain(|id| id != agent_id);
        } else {
            self.active_agent_ids.push(agent_id.to_string());
        }
        self.active_agent_id = self.active_agent_ids.first().cloned();
    }

    /// Schlüssel für `repo_state` und `repo_usage`. Bleibt ohne
    /// Normalisierung der Komponenten (die macht `checkout::path_key` zum
    /// Vergleichen), sonst fänden gespeicherte Einträge nicht mehr zurück.
    pub fn repo_state_key(path: &Path) -> String {
        // Auf Windows ist das Dateisystem case-insensitiv – Keys normalisieren, sonst gehen
        // Selections verloren wenn Pfade mal "C:\Dev\MyApp" und mal "c:\dev\myapp" lauten (Explorer, Symlink, canonicalize)
        let s = path.to_string_lossy().to_string();
        #[cfg(windows)]
        {
            s.to_lowercase()
        }
        #[cfg(not(windows))]
        {
            s
        }
    }

    /// Vergleichsschlüssel für Pfade (Favoriten, Checkout-Ziele): Komponenten
    /// normalisiert (kein abschließender Separator), auf Windows zusätzlich
    /// ohne Groß-/Kleinschreibung.
    pub fn path_key(path: &Path) -> String {
        Self::repo_state_key(&path.components().collect::<PathBuf>())
    }

    /// Ist das Repo/der Worktree als Favorit markiert?
    pub fn is_favorite_repo(&self, path: &Path) -> bool {
        let key = Self::path_key(path);
        self.favorite_repos.contains(&key)
    }

    /// Favorit setzen bzw. entfernen. Aufrufer sortieren die Liste neu
    /// (`repo_sort_dirty`).
    pub fn toggle_favorite_repo(&mut self, path: &Path) {
        toggle_entry(&mut self.favorite_repos, Self::path_key(path));
    }

    /// Ist die Claude Session (ID) als Favorit markiert?
    pub fn is_favorite_session(&self, id: &str) -> bool {
        self.favorite_sessions.iter().any(|s| s == id)
    }

    /// Favorit setzen bzw. entfernen.
    pub fn toggle_favorite_session(&mut self, id: &str) {
        toggle_entry(&mut self.favorite_sessions, id.to_string());
    }

    /// Bevorzugte Solution des Repos (relativer Pfad).
    pub fn favorite_solution(&self, repo_path: &Path) -> Option<&Path> {
        self.get_repo_state(repo_path)?.favorite_solution.as_deref()
    }

    /// `relative` als bevorzugte Solution setzen bzw. (schon gesetzt)
    /// entfernen.
    pub fn toggle_favorite_solution(&mut self, repo_path: &Path, relative: &Path) {
        let state = self.get_repo_state_mut(repo_path);
        if state.favorite_solution.as_deref() == Some(relative) {
            state.favorite_solution = None;
        } else {
            state.favorite_solution = Some(relative.to_path_buf());
        }
    }

    pub fn get_repo_state(&self, repo_path: &Path) -> Option<&RepoUiState> {
        let key = Self::repo_state_key(repo_path);
        self.repo_state.get(&key)
    }

    pub fn get_repo_state_mut(&mut self, repo_path: &Path) -> &mut RepoUiState {
        let key = Self::repo_state_key(repo_path);
        self.repo_state.entry(key).or_default()
    }

    pub fn set_repo_profile_override(&mut self, repo_path: &Path, profile_id: Option<String>) {
        let state = self.get_repo_state_mut(repo_path);
        state.profile_override = profile_id;
    }

    pub fn get_effective_profile_for_repo(&self, repo_path: &Path) -> &LanguageProfile {
        if let Some(state) = self.get_repo_state(repo_path) {
            if let Some(override_id) = &state.profile_override {
                if let Some(p) = self.get_profile(override_id) {
                    return p;
                }
            }
        }
        self.get_active_profile()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use tempfile::tempdir;

    // --- TerminalPreference / TerminalConfig ---
    #[test]
    fn terminal_default_is_auto() {
        assert_eq!(TerminalPreference::default(), TerminalPreference::Auto);
    }

    #[test]
    fn terminal_all_variants_exist() {
        let variants = [
            TerminalPreference::Auto,
            TerminalPreference::WindowsTerminal,
            TerminalPreference::Cmd,
            TerminalPreference::Powershell,
            TerminalPreference::Custom("myterm".to_string()),
        ];
        assert_eq!(variants.len(), 5);
        match &variants[4] {
            TerminalPreference::Custom(s) => assert_eq!(s, "myterm"),
            _ => panic!("expected Custom"),
        }
    }

    #[test]
    fn terminal_serde_roundtrip_snake_case() {
        for pref in [
            TerminalPreference::Auto,
            TerminalPreference::WindowsTerminal,
            TerminalPreference::Cmd,
            TerminalPreference::Powershell,
            TerminalPreference::Custom("a & b".to_string()),
        ] {
            let json = serde_json::to_string(&pref).unwrap();
            // snake_case check: WindowsTerminal -> "windows_terminal"
            if pref == TerminalPreference::WindowsTerminal {
                assert!(json.contains("windows_terminal"));
            }
            let de: TerminalPreference = serde_json::from_str(&json).unwrap();
            assert_eq!(pref, de);
        }
    }

    #[test]
    fn terminal_custom_stores_string() {
        let c = TerminalPreference::Custom("".to_string());
        if let TerminalPreference::Custom(s) = c {
            assert_eq!(s, "");
        } else {
            panic!();
        }
        let c2 = TerminalPreference::Custom("with spaces".to_string());
        let json = serde_json::to_string(&c2).unwrap();
        let de: TerminalPreference = serde_json::from_str(&json).unwrap();
        assert_eq!(c2, de);
    }

    #[test]
    fn terminal_config_default() {
        let tc = TerminalConfig::default();
        assert_eq!(tc.preference, TerminalPreference::Auto);
        assert_eq!(tc.fallback, TerminalPreference::Cmd);
    }

    #[test]
    fn terminal_config_serde_roundtrip() {
        let tc = TerminalConfig {
            preference: TerminalPreference::Custom("alacritty".to_string()),
            fallback: TerminalPreference::Powershell,
        };
        let json = serde_json::to_string(&tc).unwrap();
        let de: TerminalConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(
            de.preference,
            TerminalPreference::Custom("alacritty".to_string())
        );
        assert_eq!(de.fallback, TerminalPreference::Powershell);
    }

    // --- Theme ---
    #[test]
    fn theme_variants_are_five() {
        let all = Theme::all();
        assert_eq!(all.len(), 5);
        assert!(all.contains(&Theme::Light));
        assert!(all.contains(&Theme::Dark));
        assert!(all.contains(&Theme::Nord));
        assert!(all.contains(&Theme::Dracula));
        assert!(all.contains(&Theme::Solarized));
    }

    #[test]
    fn theme_display_name_all() {
        assert_eq!(Theme::Light.display_name(), "Light");
        assert_eq!(Theme::Dark.display_name(), "Dark");
        assert_eq!(Theme::Nord.display_name(), "Nord");
        assert_eq!(Theme::Dracula.display_name(), "Dracula");
        assert_eq!(Theme::Solarized.display_name(), "Solarized Light");
    }

    #[test]
    fn theme_all_returns_five() {
        assert_eq!(Theme::all().len(), 5);
    }

    #[test]
    fn theme_default_is_light() {
        assert_eq!(Theme::default(), Theme::Light);
    }

    #[test]
    fn theme_serde_roundtrip_snake_case() {
        for theme in Theme::all() {
            let json = serde_json::to_string(&theme).unwrap();
            // snake_case: Solarized -> "solarized"
            let de: Theme = serde_json::from_str(&json).unwrap();
            assert_eq!(theme, de);
        }
        let json = serde_json::to_string(&Theme::Dark).unwrap();
        assert!(json.contains("dark"));
        let json_sol = serde_json::to_string(&Theme::Solarized).unwrap();
        assert!(json_sol.contains("solarized"));
    }

    // --- IdeConfig ---
    #[test]
    fn ide_effective_program_with_program() {
        let ide = IdeConfig {
            id: "vscode".to_string(),
            display_name: "VS Code".to_string(),
            program: "code".to_string(),
            args: vec!["{file}".to_string()],
            command: Some("devenv /something".to_string()),
            use_shell: false,
            allow_unsafe: false,
            no_args: false,

            icon: None,
        };
        assert_eq!(ide.effective_program(), "code");
    }

    #[test]
    fn ide_effective_program_from_command() {
        let ide = IdeConfig {
            id: "test".to_string(),
            display_name: "Test".to_string(),
            program: "".to_string(),
            args: vec![],
            command: Some("devenv /something".to_string()),
            use_shell: false,
            allow_unsafe: false,
            no_args: false,

            icon: None,
        };
        assert_eq!(ide.effective_program(), "devenv");
        let ide2 = IdeConfig {
            program: "".to_string(),
            command: Some("  rider   --foo".to_string()),
            ..ide.clone()
        };
        assert_eq!(ide2.effective_program(), "rider");
    }

    #[test]
    fn ide_effective_program_fallback_code() {
        let ide = IdeConfig {
            id: "test".to_string(),
            display_name: "Test".to_string(),
            program: "".to_string(),
            args: vec![],
            command: None,
            use_shell: false,
            allow_unsafe: false,
            no_args: false,

            icon: None,
        };
        assert_eq!(ide.effective_program(), "code");
        let ide2 = IdeConfig {
            program: "".to_string(),
            command: Some("".to_string()),
            ..ide.clone()
        };
        // empty command split_whitespace -> None -> fallback code
        assert_eq!(ide2.effective_program(), "code");
    }

    #[test]
    fn ide_effective_args_with_args() {
        let ide = IdeConfig {
            id: "test".to_string(),
            display_name: "Test".to_string(),
            program: "code".to_string(),
            args: vec!["{file}".to_string(), "--reuse-window".to_string()],
            command: Some("code other".to_string()),
            use_shell: false,
            allow_unsafe: false,
            no_args: false,

            icon: None,
        };
        assert_eq!(ide.effective_args(), vec!["{file}", "--reuse-window"]);
    }

    #[test]
    fn ide_effective_args_from_command() {
        let ide = IdeConfig {
            id: "test".to_string(),
            display_name: "Test".to_string(),
            program: "".to_string(),
            args: vec![],
            command: Some("cmd arg1 arg2".to_string()),
            use_shell: false,
            allow_unsafe: false,
            no_args: false,

            icon: None,
        };
        assert_eq!(ide.effective_args(), vec!["arg1", "arg2"]);
    }

    #[test]
    fn ide_effective_args_fallback_file() {
        let ide = IdeConfig {
            id: "test".to_string(),
            display_name: "Test".to_string(),
            program: "".to_string(),
            args: vec![],
            command: Some("code".to_string()),
            use_shell: false,
            allow_unsafe: false,
            no_args: false,

            icon: None,
        };
        assert_eq!(ide.effective_args(), vec!["{file}"]);
        let ide2 = IdeConfig {
            command: None,
            ..ide.clone()
        };
        assert_eq!(ide2.effective_args(), vec!["{file}"]);
    }

    #[test]
    fn ide_args_priority_over_command() {
        let ide = IdeConfig {
            id: "test".to_string(),
            display_name: "Test".to_string(),
            program: "code".to_string(),
            args: vec!["custom".to_string()],
            command: Some("other arg".to_string()),
            use_shell: false,
            allow_unsafe: false,
            no_args: false,

            icon: None,
        };
        assert_eq!(ide.effective_args(), vec!["custom"]);
    }

    #[test]
    fn ide_serialization_roundtrip() {
        let ide = IdeConfig {
            id: "vs2022".to_string(),
            display_name: "Visual Studio".to_string(),
            program: "devenv".to_string(),
            args: vec!["{file}".to_string()],
            command: None,
            use_shell: true,
            allow_unsafe: true,
            no_args: false,

            icon: None,
        };
        let json = serde_json::to_string(&ide).unwrap();
        let de: IdeConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(de.id, "vs2022");
        assert_eq!(de.program, "devenv");
        assert!(de.use_shell);
        assert!(de.allow_unsafe);
    }

    // --- LanguageProfile ---
    #[test]
    fn profile_normalized_extension_adds_dot() {
        let p = LanguageProfile {
            id: "test".to_string(),
            display_name: "Test".to_string(),
            file_extension: "sln".to_string(),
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
        };
        assert_eq!(p.normalized_extension(), ".sln");
        let p2 = LanguageProfile {
            file_extension: ".sln".to_string(),
            ..p.clone()
        };
        assert_eq!(p2.normalized_extension(), ".sln");
    }

    #[test]
    fn profile_normalized_extension_lowercases() {
        let p = LanguageProfile {
            id: "test".to_string(),
            display_name: "Test".to_string(),
            file_extension: ".SLN".to_string(),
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
        };
        assert_eq!(p.normalized_extension(), ".sln");
        let p2 = LanguageProfile {
            file_extension: "SLN".to_string(),
            ..p.clone()
        };
        assert_eq!(p2.normalized_extension(), ".sln");
    }

    #[test]
    fn profile_normalized_extension_trims() {
        let p = LanguageProfile {
            id: "test".to_string(),
            display_name: "Test".to_string(),
            file_extension: " .sln ".to_string(),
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
        };
        assert_eq!(p.normalized_extension(), ".sln");
    }

    #[test]
    fn profile_matches_wildcard_case_insensitive() {
        let p = LanguageProfile {
            id: "dotnet".to_string(),
            display_name: ".NET".to_string(),
            file_extension: ".sln".to_string(),
            file_pattern: Some("*.sln".to_string()),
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
        };
        assert!(p.matches_file(Path::new("foo.sln")));
        assert!(p.matches_file(Path::new("FOO.SLN")));
        assert!(!p.matches_file(Path::new("foo.txt")));
    }

    #[test]
    fn profile_matches_exact_filename() {
        let p = LanguageProfile {
            id: "rust".to_string(),
            display_name: "Rust".to_string(),
            file_extension: ".toml".to_string(),
            file_pattern: Some("Cargo.toml".to_string()),
            max_scan_depth: 2,
            ides: vec![],
            default_ide_id: None,
            ide_order: Vec::new(),
            hidden_ide_ids: Vec::new(),
            hidden_agent_ids: Vec::new(),
            agent_order: Vec::new(),
            show_shell: true,
            show_explorer: true,
            config_selectors: Vec::new(),
        };
        assert!(p.matches_file(Path::new("Cargo.toml")));
        assert!(!p.matches_file(Path::new("foo.toml")));
        assert!(!p.matches_file(Path::new("cargo.toml"))); // exact case-sensitive for non-wildcard
    }

    #[test]
    fn profile_matches_without_pattern_uses_extension() {
        let p = LanguageProfile {
            id: "test".to_string(),
            display_name: "Test".to_string(),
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
        };
        assert!(p.matches_file(Path::new("main.rs")));
        assert!(p.matches_file(Path::new("MAIN.RS")));
        assert!(!p.matches_file(Path::new("main.txt")));
        assert!(!p.matches_file(Path::new("Makefile")));
    }

    #[test]
    fn profile_matches_custom_pattern_exact() {
        let p = LanguageProfile {
            id: "java".to_string(),
            display_name: "Java".to_string(),
            file_extension: ".xml".to_string(),
            file_pattern: Some("pom.xml".to_string()),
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
        };
        assert!(p.matches_file(Path::new("pom.xml")));
        assert!(!p.matches_file(Path::new("build.gradle")));
    }

    #[test]
    fn profile_matches_comma_separated_patterns() {
        let p = LanguageProfile {
            id: "java".to_string(),
            display_name: "Java".to_string(),
            file_extension: ".xml".to_string(),
            file_pattern: Some("pom.xml,build.gradle".to_string()),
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
        };
        assert!(p.matches_file(Path::new("pom.xml")));
        assert!(p.matches_file(Path::new("build.gradle")));
        assert!(!p.matches_file(Path::new("other.txt")));
        // with spaces around comma
        let p2 = LanguageProfile {
            file_pattern: Some(" pom.xml , build.gradle ".to_string()),
            ..p.clone()
        };
        assert!(p2.matches_file(Path::new("pom.xml")));
    }

    #[test]
    fn profile_matches_no_extension_file_false() {
        let p = LanguageProfile {
            id: "test".to_string(),
            display_name: "Test".to_string(),
            file_extension: ".sln".to_string(),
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
        };
        assert!(!p.matches_file(Path::new("Makefile")));
    }

    #[test]
    fn profile_dotnet_default_shape() {
        let p = default_dotnet_profile();
        assert_eq!(p.id, "dotnet");
        assert_eq!(p.display_name, ".NET");
        assert_eq!(p.file_extension, ".sln");
        assert_eq!(p.file_pattern.as_deref(), Some(DOTNET_SOLUTIONS));
        assert_eq!(p.ides.len(), 3);
        assert_eq!(p.default_ide_id, Some("vs2022".to_string()));
        assert!(p.ides.iter().any(|i| i.id == "vs2022"));
        assert!(p.ides.iter().any(|i| i.id == "vscode"));
        assert!(p.ides.iter().any(|i| i.id == "rider"));
    }

    #[test]
    fn profile_serialization_roundtrip() {
        let p = LanguageProfile {
            id: "test".to_string(),
            display_name: "Test".to_string(),
            file_extension: ".txt".to_string(),
            file_pattern: Some("*.txt".to_string()),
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
        };
        let json = serde_json::to_string(&p).unwrap();
        let de: LanguageProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(de.id, "test");
        assert_eq!(de.file_extension, ".txt");
    }

    // --- AgentLaunchMode & AgentProfile ---
    #[test]
    fn agent_launch_mode_default_is_terminal() {
        assert_eq!(AgentLaunchMode::default(), AgentLaunchMode::Terminal);
    }

    #[test]
    fn agent_launch_mode_serde_roundtrip() {
        for mode in [AgentLaunchMode::Terminal, AgentLaunchMode::Detached] {
            let json = serde_json::to_string(&mode).unwrap();
            let de: AgentLaunchMode = serde_json::from_str(&json).unwrap();
            assert_eq!(mode, de);
        }
        let json = serde_json::to_string(&AgentLaunchMode::Detached).unwrap();
        assert!(json.contains("detached"));
    }

    #[test]
    fn agent_profile_defaults() {
        let a = &default_agents()[0];
        assert_eq!(a.launch_mode, AgentLaunchMode::Terminal);
        assert_eq!(a.terminal_override, None);
        assert!(a.args.is_empty());
        assert_eq!(a.command, None);
    }

    #[test]
    fn agent_profile_custom_terminal_override() {
        let mut a = default_agents()[0].clone();
        a.terminal_override = Some(TerminalPreference::Custom("myterm".to_string()));
        assert_eq!(
            a.terminal_override,
            Some(TerminalPreference::Custom("myterm".to_string()))
        );
        let json = serde_json::to_string(&a).unwrap();
        let de: AgentProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(de.terminal_override, a.terminal_override);
    }

    #[test]
    fn default_agents_include_expected() {
        let agents = default_agents();
        assert_eq!(agents.len(), 6);
        let ids: Vec<_> = agents.iter().map(|a| a.id.as_str()).collect();
        for expected in ["claude", "codex", "gemini", "copilot", "cursor", "aider"] {
            assert!(ids.contains(&expected), "missing {}", expected);
        }
    }

    #[test]
    fn agent_profile_serialization() {
        let a = AgentProfile {
            id: "test".to_string(),
            display_name: "Test".to_string(),
            program: "echo".to_string(),
            args: vec!["--foo".to_string()],
            command: Some("echo hi".to_string()),
            launch_mode: AgentLaunchMode::Detached,
            terminal_override: Some(TerminalPreference::Cmd),

            icon: None,
        };
        let json = serde_json::to_string(&a).unwrap();
        let de: AgentProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(de.id, "test");
        assert_eq!(de.launch_mode, AgentLaunchMode::Detached);
    }

    // --- RepoUiState ---
    #[test]
    fn default_profile_includes_solution_filters() {
        let profile = default_dotnet_profile();
        for file in ["app.sln", "app.SLNF", "app.slnx"] {
            assert!(profile.matches_file(Path::new(file)), "{file}");
        }
        assert!(!profile.matches_file(Path::new("app.sln.bak")));
    }

    #[test]
    fn repo_ui_state_default_none() {
        let s = RepoUiState::default();
        assert!(s.selected_solution.is_none());
        assert!(s.selected_ide.is_none());
        assert!(s.profile_override.is_none());
    }

    #[test]
    fn repo_ui_state_fields_can_hold_values() {
        let s = RepoUiState {
            selected_solution: Some(PathBuf::from("/tmp/foo.sln")),
            selected_ide: Some("vscode".to_string()),
            profile_override: Some("dotnet".to_string()),
            favorite_solution: None,
            ..Default::default()
        };
        assert_eq!(s.selected_solution, Some(PathBuf::from("/tmp/foo.sln")));
        assert_eq!(s.selected_ide, Some("vscode".to_string()));
        assert_eq!(s.profile_override, Some("dotnet".to_string()));
    }

    #[test]
    fn repo_ui_state_serde_roundtrip() {
        let s = RepoUiState {
            selected_solution: Some(PathBuf::from("/a/b.sln")),
            selected_ide: Some("vs2022".to_string()),
            profile_override: Some("dotnet".to_string()),
            favorite_solution: Some(PathBuf::from("src/b.sln")),
            startup_programs: HashMap::from([("src/b.sln".into(), "bin/b.exe".into())]),
        };
        let json = serde_json::to_string(&s).unwrap();
        let de: RepoUiState = serde_json::from_str(&json).unwrap();
        assert_eq!(de.selected_solution, s.selected_solution);
        assert_eq!(de.favorite_solution, s.favorite_solution);
        assert_eq!(de.startup_programs, s.startup_programs);
        assert_eq!(de.profile_override, s.profile_override);
    }

    // --- AppConfig Default & Roots ---
    #[test]
    fn default_has_valid_depth() {
        let cfg = AppConfig::default();
        assert!(cfg.max_depth >= 1 && cfg.max_depth <= 10);
        assert!(!cfg.profiles.is_empty());
        assert_eq!(cfg.active_profile_id, "dotnet");
        assert!(!cfg.agents.is_empty());
    }

    #[test]
    fn config_default_has_valid_state() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.max_depth, 2);
        assert_eq!(cfg.config_version, default_config_version());
        assert_eq!(cfg.active_profile_id, "dotnet");
        assert!(!cfg.profiles.is_empty());
        assert_eq!(cfg.agents.len(), 6);
        assert_eq!(cfg.theme, Theme::Light);
        assert_eq!(cfg.terminal.preference, TerminalPreference::Auto);
        assert_eq!(cfg.terminal.fallback, TerminalPreference::Cmd);
        assert!(cfg.repo_state.is_empty());
        assert_eq!(cfg.auto_fetch_interval_min, 10);
    }

    #[test]
    fn config_add_root_adds_and_sorts() {
        let mut cfg = AppConfig {
            roots: vec![PathBuf::from("/tmp/b")],
            ..Default::default()
        };
        cfg.add_root(PathBuf::from("/tmp/a"));
        assert_eq!(
            cfg.roots,
            vec![PathBuf::from("/tmp/a"), PathBuf::from("/tmp/b")]
        );
        cfg.add_root(PathBuf::from("/tmp/c"));
        assert_eq!(
            cfg.roots,
            vec![
                PathBuf::from("/tmp/a"),
                PathBuf::from("/tmp/b"),
                PathBuf::from("/tmp/c")
            ]
        );
    }

    #[test]
    fn config_add_root_no_duplicates() {
        let mut cfg = AppConfig {
            roots: vec![PathBuf::from("/tmp/a")],
            ..Default::default()
        };
        cfg.add_root(PathBuf::from("/tmp/a"));
        assert_eq!(cfg.roots.len(), 1);
        cfg.add_root(PathBuf::from("/tmp/a"));
        assert_eq!(cfg.roots.len(), 1);
        cfg.add_root(PathBuf::from("/tmp/b"));
        cfg.add_root(PathBuf::from("/tmp/b"));
        assert_eq!(cfg.roots.len(), 2);
    }

    #[test]
    fn config_remove_root_existing() {
        let mut cfg = AppConfig {
            roots: vec![PathBuf::from("/tmp/a"), PathBuf::from("/tmp/b")],
            ..Default::default()
        };
        cfg.remove_root(Path::new("/tmp/a"));
        assert_eq!(cfg.roots, vec![PathBuf::from("/tmp/b")]);
        cfg.remove_root(Path::new("/tmp/b"));
        assert!(cfg.roots.is_empty());
    }

    #[test]
    fn config_remove_root_noop_when_missing() {
        let mut cfg = AppConfig {
            roots: vec![PathBuf::from("/tmp/a")],
            ..Default::default()
        };
        cfg.remove_root(Path::new("/tmp/missing"));
        assert_eq!(cfg.roots.len(), 1);
        assert_eq!(cfg.roots[0], PathBuf::from("/tmp/a"));
    }

    // --- AppConfig Profile & Repo State ---
    #[test]
    fn config_get_profile_by_id_found() {
        let cfg = AppConfig::default();
        let p = cfg.get_profile("dotnet");
        assert!(p.is_some());
        assert_eq!(p.unwrap().id, "dotnet");
    }

    #[test]
    fn config_get_profile_by_id_not_found() {
        let cfg = AppConfig::default();
        assert!(cfg.get_profile("nonexistent").is_none());
        // empty profiles case via manual cfg
        let empty_cfg = AppConfig {
            profiles: vec![],
            ..Default::default()
        };
        assert!(empty_cfg.get_profile("dotnet").is_none());
    }

    #[test]
    fn config_get_active_profile_found_or_fallback() {
        let mut cfg = AppConfig::default();
        // valid
        let active = cfg.get_active_profile();
        assert_eq!(active.id, "dotnet");
        // invalid -> fallback to first
        cfg.active_profile_id = "invalid".to_string();
        let fallback = cfg.get_active_profile();
        assert_eq!(fallback.id, cfg.profiles[0].id);
    }

    #[test]
    fn favorites_roundtrip() {
        let mut cfg = AppConfig::default();
        cfg.toggle_favorite_repo(Path::new("/a/app"));
        cfg.toggle_favorite_session("s-1");
        let json = serde_json::to_string(&cfg).unwrap();
        let back: AppConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back.favorite_repos, cfg.favorite_repos);
        assert_eq!(back.favorite_sessions, vec!["s-1".to_string()]);
        assert!(back.is_favorite_repo(Path::new("/a/app")));
    }

    #[test]
    fn old_config_without_favorites_loads() {
        let cfg: AppConfig = serde_json::from_str(r#"{"roots":[],"max_depth":2}"#).unwrap();
        assert!(cfg.favorite_repos.is_empty());
        assert!(cfg.favorite_sessions.is_empty());
    }

    #[test]
    fn toggle_favorite_repo_twice_removes() {
        let mut cfg = AppConfig::default();
        let p = Path::new("/a/app");
        cfg.toggle_favorite_repo(p);
        assert!(cfg.is_favorite_repo(p));
        cfg.toggle_favorite_repo(p);
        assert!(!cfg.is_favorite_repo(p));
        assert!(cfg.favorite_repos.is_empty());
        cfg.toggle_favorite_session("x");
        cfg.toggle_favorite_session("x");
        assert!(!cfg.is_favorite_session("x"));
    }

    #[test]
    fn favorite_solution_toggles() {
        let mut cfg = AppConfig::default();
        let repo = Path::new("/tmp/repo");
        assert_eq!(cfg.favorite_solution(repo), None);
        cfg.toggle_favorite_solution(repo, Path::new("src/a.sln"));
        assert_eq!(cfg.favorite_solution(repo), Some(Path::new("src/a.sln")));
        cfg.toggle_favorite_solution(repo, Path::new("b.sln"));
        assert_eq!(cfg.favorite_solution(repo), Some(Path::new("b.sln")));
        cfg.toggle_favorite_solution(repo, Path::new("b.sln"));
        assert_eq!(cfg.favorite_solution(repo), None);
    }

    #[test]
    fn favorite_repo_key_is_normalized() {
        let mut cfg = AppConfig::default();
        #[cfg(windows)]
        {
            cfg.toggle_favorite_repo(Path::new(r"C:\Dev\App"));
            assert!(cfg.is_favorite_repo(Path::new(r"c:\dev\app")));
        }
        #[cfg(not(windows))]
        {
            cfg.toggle_favorite_repo(Path::new("/a/App"));
            assert!(cfg.is_favorite_repo(Path::new("/a/App/")));
        }
    }

    #[test]
    fn config_get_repo_state_found() {
        let mut cfg = AppConfig::default();
        let path = PathBuf::from("/tmp/repo");
        assert!(cfg.get_repo_state(&path).is_none());
        cfg.get_repo_state_mut(&path).selected_ide = Some("vscode".to_string());
        assert!(cfg.get_repo_state(&path).is_some());
        assert_eq!(
            cfg.get_repo_state(&path).unwrap().selected_ide,
            Some("vscode".to_string())
        );
    }

    #[test]
    fn config_get_repo_state_mut_creates_default() {
        let mut cfg = AppConfig::default();
        let path = Path::new("/tmp/new_repo");
        let state = cfg.get_repo_state_mut(path);
        assert!(state.selected_solution.is_none());
        // second call returns same entry
        cfg.get_repo_state_mut(path).profile_override = Some("dotnet".to_string());
        assert_eq!(
            cfg.get_repo_state(path).unwrap().profile_override,
            Some("dotnet".to_string())
        );
    }

    #[test]
    fn config_set_repo_profile_override() {
        let mut cfg = AppConfig::default();
        let path = PathBuf::from("/tmp/repo");
        cfg.set_repo_profile_override(&path, Some("dotnet".to_string()));
        assert_eq!(
            cfg.get_repo_state(&path).unwrap().profile_override,
            Some("dotnet".to_string())
        );
        cfg.set_repo_profile_override(&path, None);
        assert_eq!(cfg.get_repo_state(&path).unwrap().profile_override, None);
    }

    #[test]
    fn config_get_effective_profile_uses_override() {
        let mut cfg = AppConfig::default();
        // add custom profile
        cfg.profiles.push(LanguageProfile {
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
        // without override -> active (dotnet)
        assert_eq!(cfg.get_effective_profile_for_repo(&path).id, "dotnet");
        // with valid override
        cfg.set_repo_profile_override(&path, Some("rust".to_string()));
        assert_eq!(cfg.get_effective_profile_for_repo(&path).id, "rust");
    }

    #[test]
    fn config_get_effective_profile_fallback_global() {
        let mut cfg = AppConfig::default();
        let path = PathBuf::from("/tmp/repo");
        cfg.set_repo_profile_override(&path, Some("invalid_id".to_string()));
        // invalid override -> fallback to active
        assert_eq!(cfg.get_effective_profile_for_repo(&path).id, "dotnet");
        cfg.set_repo_profile_override(&path, None);
        assert_eq!(cfg.get_effective_profile_for_repo(&path).id, "dotnet");
    }

    // --- Agents ---
    #[test]
    fn config_get_active_agent_prefers_ids() {
        let cfg = AppConfig {
            active_agent_ids: vec!["codex".to_string()],
            active_agent_id: Some("claude".to_string()),
            ..Default::default()
        };
        let agent = cfg.get_active_agent().unwrap();
        assert_eq!(agent.id, "codex");
    }

    #[test]
    fn config_get_active_agent_fallback_deprecated() {
        let mut cfg = AppConfig {
            active_agent_ids: vec![],
            active_agent_id: Some("gemini".to_string()),
            ..Default::default()
        };
        let agent = cfg.get_active_agent().unwrap();
        assert_eq!(agent.id, "gemini");
        // both empty -> first
        cfg.active_agent_id = None;
        cfg.active_agent_ids = vec![];
        let agent2 = cfg.get_active_agent().unwrap();
        assert_eq!(agent2.id, cfg.agents[0].id);
    }

    #[test]
    fn config_get_active_agents_multiple() {
        let mut cfg = AppConfig {
            active_agent_ids: vec![
                "claude".to_string(),
                "codex".to_string(),
                "invalid".to_string(),
            ],
            ..Default::default()
        };
        let agents = cfg.get_active_agents();
        assert_eq!(agents.len(), 2);
        assert_eq!(agents[0].id, "claude");
        assert_eq!(agents[1].id, "codex");
        // deprecated fallback
        cfg.active_agent_ids = vec![];
        cfg.active_agent_id = Some("claude".to_string());
        let agents2 = cfg.get_active_agents();
        assert_eq!(agents2.len(), 1);
        assert_eq!(agents2[0].id, "claude");
    }

    #[test]
    fn config_is_agent_active() {
        let mut cfg = AppConfig {
            active_agent_ids: vec!["claude".to_string()],
            ..Default::default()
        };
        assert!(cfg.is_agent_active("claude"));
        assert!(!cfg.is_agent_active("codex"));
        cfg.active_agent_ids = vec![];
        cfg.active_agent_id = Some("codex".to_string());
        assert!(cfg.is_agent_active("codex"));
        assert!(!cfg.is_agent_active("claude"));
        cfg.active_agent_id = None;
        assert!(!cfg.is_agent_active("claude"));
    }

    #[test]
    fn config_toggle_agent_active_add_remove_sync() {
        let mut cfg = AppConfig {
            active_agent_ids: vec!["claude".to_string()],
            ..Default::default()
        };
        cfg.toggle_agent_active("codex");
        assert!(cfg.active_agent_ids.contains(&"codex".to_string()));
        assert_eq!(cfg.active_agent_id, Some("claude".to_string()));
        cfg.toggle_agent_active("claude");
        assert!(!cfg.active_agent_ids.contains(&"claude".to_string()));
        assert_eq!(cfg.active_agent_id, Some("codex".to_string()));
        // remove last -> empty allowed
        cfg.toggle_agent_active("codex");
        assert!(cfg.active_agent_ids.is_empty());
        assert_eq!(cfg.active_agent_id, None);
        // add again
        cfg.toggle_agent_active("aider");
        assert_eq!(cfg.active_agent_ids, vec!["aider".to_string()]);
        assert_eq!(cfg.active_agent_id, Some("aider".to_string()));
    }

    // --- Persistence / Migration / Validation ---
    #[test]
    fn save_and_load_roundtrip() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.json");
        let cfg = AppConfig {
            roots: vec![PathBuf::from("/tmp/a"), PathBuf::from("/tmp/b")],
            max_depth: 3,
            ..Default::default()
        };
        let data = serde_json::to_string_pretty(&cfg).unwrap();
        std::fs::write(&path, data).unwrap();
        let loaded: AppConfig =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(loaded.roots.len(), 2);
        assert_eq!(loaded.max_depth, 3);
        assert_eq!(loaded.config_version, default_config_version());
    }

    #[test]
    fn config_path_returns_some() {
        let path = AppConfig::config_path();
        assert!(path.is_some());
        assert!(path.unwrap().ends_with("config.json"));
    }

    #[test]
    fn migration_old_config() {
        let old_json = r#"{"roots":["/tmp/a"],"max_depth":2}"#;
        let mut cfg: AppConfig = serde_json::from_str(old_json).unwrap();
        // Nach try_load Logik sollten defaults injiziert werden
        if cfg.profiles.is_empty() {
            cfg.profiles = default_profiles();
        }
        if cfg.active_profile_id.is_empty() {
            cfg.active_profile_id = default_active_profile();
        }
        assert!(!cfg.profiles.is_empty());
        assert_eq!(cfg.profiles[0].id, "dotnet");
    }

    #[test]
    fn config_migration_v1_to_v2_injects_defaults() {
        let json = r#"{"roots":[],"max_depth":2,"config_version":1,"active_profile_id":"","profiles":[],"agents":[]}"#;
        let mut cfg: AppConfig = serde_json::from_str(json).unwrap();
        // simulate <2 migration
        if cfg.config_version < 2 {
            if cfg.profiles.is_empty() {
                cfg.profiles = default_profiles();
            }
            if cfg.agents.is_empty() {
                cfg.agents = default_agents();
            }
            if cfg.active_profile_id.is_empty() {
                cfg.active_profile_id = default_active_profile();
            }
            cfg.config_version = 2;
        }
        assert_eq!(cfg.config_version, 2);
        assert!(!cfg.profiles.is_empty());
        assert!(!cfg.agents.is_empty());
        assert_eq!(cfg.active_profile_id, "dotnet");
    }

    #[test]
    fn config_migration_v3_to_v4_removes_auto_profiles() {
        // simulate v3 config with old auto ids
        let mut cfg = AppConfig {
            config_version: 3,
            ..Default::default()
        };
        // add old auto profiles
        for id in ["rust", "node", "python"] {
            cfg.profiles.push(LanguageProfile {
                id: id.to_string(),
                display_name: id.to_string(),
                file_extension: ".txt".to_string(),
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
        }
        // simulate v4 migration retain logic
        let keep = ["dotnet"];
        let old_auto = ["rust", "node", "python", "java", "go", "cpp"];
        cfg.profiles.retain(|p| {
            if keep.contains(&p.id.as_str()) {
                true
            } else {
                !old_auto.contains(&p.id.as_str())
            }
        });
        assert!(cfg.profiles.iter().any(|p| p.id == "dotnet"));
        assert!(!cfg.profiles.iter().any(|p| p.id == "rust"));
        // custom kept - dotnet still there
        cfg.profiles.push(LanguageProfile {
            id: "custom".to_string(),
            display_name: "Custom".to_string(),
            file_extension: ".custom".to_string(),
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
        let has_custom = cfg.profiles.iter().any(|p| p.id == "custom");
        assert!(has_custom);
    }

    #[test]
    fn config_validation_max_depth_clamped() {
        // simulate try_load clamping
        let mut cfg = AppConfig {
            max_depth: 0,
            ..Default::default()
        };
        if cfg.max_depth == 0 {
            cfg.max_depth = 2;
        }
        assert_eq!(cfg.max_depth, 2);
        cfg.max_depth = 99;
        if cfg.max_depth > 10 {
            cfg.max_depth = 10;
        }
        assert_eq!(cfg.max_depth, 10);
        cfg.max_depth = 5;
        if cfg.max_depth == 0 {
            cfg.max_depth = 2;
        }
        if cfg.max_depth > 10 {
            cfg.max_depth = 10;
        }
        assert_eq!(cfg.max_depth, 5);
    }

    #[test]
    fn config_validation_roots_normalized() {
        let mut cfg = AppConfig {
            roots: vec![
                PathBuf::from("/tmp/b"),
                PathBuf::from("/tmp/a"),
                PathBuf::from("/tmp/a"),
                PathBuf::from(""),
            ],
            ..Default::default()
        };
        cfg.roots.retain(|p| !p.as_os_str().is_empty());
        cfg.roots.sort();
        cfg.roots.dedup();
        assert_eq!(
            cfg.roots,
            vec![PathBuf::from("/tmp/a"), PathBuf::from("/tmp/b")]
        );
    }

    #[test]
    fn config_validation_profiles_normalized() {
        let mut p = LanguageProfile {
            id: " TEST ".to_string(),
            display_name: "Test".to_string(),
            file_extension: " SLN ".to_string(),
            file_pattern: None,
            max_scan_depth: 0,
            ides: vec![],
            default_ide_id: None,
            ide_order: Vec::new(),
            hidden_ide_ids: Vec::new(),
            hidden_agent_ids: Vec::new(),
            agent_order: Vec::new(),
            show_shell: true,
            show_explorer: true,
            config_selectors: Vec::new(),
        };
        // simulate validation
        p.file_extension = p.normalized_extension();
        assert_eq!(p.file_extension, ".sln");
        if p.max_scan_depth == 0 {
            p.max_scan_depth = 3;
        }
        assert_eq!(p.max_scan_depth, 3);
        p.max_scan_depth = 99;
        if p.max_scan_depth > 4 {
            p.max_scan_depth = 4;
        }
        assert_eq!(p.max_scan_depth, 4);
        p.id = p.id.trim().to_lowercase();
        assert_eq!(p.id, "test");
        let mut p2 = LanguageProfile {
            id: "   ".to_string(),
            display_name: "X".to_string(),
            file_extension: ".txt".to_string(),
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
        };
        p2.id = p2.id.trim().to_lowercase();
        if p2.id.is_empty() {
            p2.id = "custom".to_string();
        }
        assert_eq!(p2.id, "custom");
    }

    #[test]
    fn config_validation_profiles_dedup_last_wins() {
        let mut cfg = AppConfig {
            profiles: vec![
                LanguageProfile {
                    id: "dotnet".to_string(),
                    display_name: "First".to_string(),
                    file_extension: ".sln".to_string(),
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
                },
                LanguageProfile {
                    id: "dotnet".to_string(),
                    display_name: "Second".to_string(),
                    file_extension: ".sln".to_string(),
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
                },
            ],
            ..Default::default()
        };
        // dedup like try_load
        {
            let mut seen = std::collections::HashSet::new();
            let mut deduped = Vec::new();
            for p in cfg.profiles.into_iter().rev() {
                if seen.insert(p.id.clone()) {
                    deduped.push(p);
                }
            }
            deduped.reverse();
            cfg.profiles = deduped;
        }
        assert_eq!(cfg.profiles.len(), 1);
        assert_eq!(cfg.profiles[0].display_name, "Second");
    }

    #[test]
    fn config_validation_active_profile_corrected() {
        let mut cfg = AppConfig {
            active_profile_id: "invalid".to_string(),
            ..Default::default()
        };
        if !cfg.profiles.iter().any(|p| p.id == cfg.active_profile_id) {
            cfg.active_profile_id = cfg.profiles.first().unwrap().id.clone();
        }
        assert_eq!(cfg.active_profile_id, "dotnet");
    }

    #[test]
    fn config_validation_agents_filtered_and_fallback() {
        let mut cfg = AppConfig {
            active_agent_ids: vec!["invalid".to_string(), "claude".to_string()],
            ..Default::default()
        };
        cfg.normalize_active_agents();
        assert_eq!(cfg.active_agent_ids, ["claude"]);
        cfg.active_agent_ids = vec!["invalid".to_string()];
        cfg.normalize_active_agents();
        assert_eq!(cfg.active_agent_ids, ["claude"]);
        cfg.toggle_agent_active("claude");
        cfg.normalize_active_agents();
        assert!(cfg.get_active_agents().is_empty());
        cfg.active_agent_id = Some("codex".into());
        cfg.normalize_active_agents();
        assert_eq!(cfg.active_agent_ids, ["codex"]);
        // empty agents fallback
        cfg.agents = vec![];
        if cfg.agents.is_empty() {
            cfg.agents = default_agents();
        }
        assert!(!cfg.agents.is_empty());
    }

    #[test]
    fn config_validation_agents_sync_deprecated() {
        let mut cfg = AppConfig::default();
        cfg.active_agent_ids = vec!["codex".to_string()];
        cfg.active_agent_id = cfg.active_agent_ids.first().cloned();
        assert_eq!(cfg.active_agent_id, Some("codex".to_string()));
        cfg.active_agent_ids = vec!["invalid".to_string()];
        // after retain it would be empty then fallback, but sync check:
        cfg.active_agent_ids
            .retain(|id| cfg.agents.iter().any(|a| &a.id == id));
        if cfg.active_agent_ids.is_empty() && !cfg.agents.is_empty() {
            cfg.active_agent_ids = vec![cfg.agents[0].id.clone()];
        }
        cfg.active_agent_id = cfg.active_agent_ids.first().cloned();
        assert_eq!(cfg.active_agent_id, Some("claude".to_string()));
    }

    #[test]
    fn profile_extension_normalized() {
        let mut p = LanguageProfile {
            id: "test".to_string(),
            display_name: "Test".to_string(),
            file_extension: "sln".to_string(),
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
        };
        assert_eq!(p.normalized_extension(), ".sln");
        p.file_extension = ".SLN".to_string();
        assert_eq!(p.normalized_extension(), ".sln");
    }

    #[test]
    fn profile_matches_file() {
        let p = LanguageProfile {
            id: "dotnet".to_string(),
            display_name: ".NET".to_string(),
            file_extension: ".sln".to_string(),
            file_pattern: Some("*.sln".to_string()),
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
        };
        assert!(p.matches_file(Path::new("foo.sln")));
        assert!(p.matches_file(Path::new("FOO.SLN")));
        assert!(!p.matches_file(Path::new("foo.txt")));

        let p2 = LanguageProfile {
            id: "rust".to_string(),
            display_name: "Rust".to_string(),
            file_extension: ".toml".to_string(),
            file_pattern: Some("Cargo.toml".to_string()),
            max_scan_depth: 2,
            ides: vec![],
            default_ide_id: None,
            ide_order: Vec::new(),
            hidden_ide_ids: Vec::new(),
            hidden_agent_ids: Vec::new(),
            agent_order: Vec::new(),
            show_shell: true,
            show_explorer: true,
            config_selectors: Vec::new(),
        };
        assert!(p2.matches_file(Path::new("Cargo.toml")));
        assert!(!p2.matches_file(Path::new("foo.toml")));
    }

    #[test]
    fn config_save_creates_directory() {
        let dir = tempdir().unwrap();
        let cfg_path = dir.path().join("nested").join("config.json");
        let cfg = AppConfig::default();
        let saved = ConfigSaveState::default();
        cfg.snapshot().unwrap().write_to(&cfg_path, &saved).unwrap();
        let tmp = cfg_path.with_extension("json.tmp");
        std::fs::write(&tmp, "unrelated").unwrap();
        cfg.snapshot().unwrap().write_to(&cfg_path, &saved).unwrap();
        assert_eq!(
            std::fs::read_to_string(cfg_path).unwrap(),
            cfg.snapshot().unwrap().json
        );
        assert_eq!(std::fs::read_to_string(tmp).unwrap(), "unrelated");
    }

    #[test]
    fn replaced_icons_are_removed_after_skipped_or_failed_saves() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.json");
        let source = dir.path().join("source.png");
        std::fs::write(&source, "image").unwrap();
        let icons = dir.path().join("icons");
        let mut cfg = AppConfig::default();
        let saved = ConfigSaveState::default();
        let import = |cfg: &mut AppConfig| {
            let import = AppConfig::copy_icon_into(&source, &icons).unwrap();
            let path = import.to_path_buf();
            cfg.agents[0].icon = Some(import.display().to_string());
            saved.accept_icons(vec![import]);
            path
        };
        let skipped = import(&mut cfg);
        drop(cfg.snapshot().unwrap());
        let failed = import(&mut cfg);
        assert!(cfg.snapshot().unwrap().write_to(&icons, &saved).is_err());
        assert!(failed.exists());
        let current = import(&mut cfg);
        cfg.snapshot().unwrap().write_to(&path, &saved).unwrap();
        assert!(!skipped.exists() && !failed.exists());
        drop(saved);
        assert!(current.exists() && source.exists());
    }

    #[test]
    fn failed_shutdown_save_discards_only_pending_icon() {
        let dir = tempdir().unwrap();
        let icons = dir.path().join("icons");
        std::fs::create_dir(&icons).unwrap();
        let old = icons.join("original.png");
        std::fs::write(&old, "original").unwrap();
        let mut cfg = AppConfig::default();
        cfg.agents[0].icon = Some(old.display().to_string());
        let state = ConfigSaveState::new(&cfg);
        let import = AppConfig::copy_icon_into(&old, &icons).unwrap();
        let pending = import.to_path_buf();
        cfg.agents[0].icon = Some(pending.display().to_string());
        state.accept_icons(vec![import]);
        assert!(cfg.snapshot().unwrap().write_to(&icons, &state).is_err());
        assert!(pending.exists());
        drop(state);
        assert!(!pending.exists());
        assert_eq!(std::fs::read_to_string(old).unwrap(), "original");
    }

    #[test]
    fn late_background_save_cannot_remove_newer_icon_or_revert_shutdown_save() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.json");
        let mut cfg = AppConfig::default();
        let saved = ConfigSaveState::new(&cfg);
        let running = cfg.snapshot().unwrap();
        let queued = cfg.snapshot().unwrap();
        let import = tempfile::NamedTempFile::new_in(dir.path())
            .unwrap()
            .into_temp_path();
        let icon = import.to_path_buf();
        cfg.agents[0].icon = Some(icon.display().to_string());
        saved.accept_icons(vec![import]);
        running.write_to(&path, &saved).unwrap();
        assert!(icon.exists());
        cfg.snapshot().unwrap().write_to(&path, &saved).unwrap();
        queued.write_to(&path, &saved).unwrap();
        drop(saved);
        let disk: AppConfig = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(disk.agents[0].icon, cfg.agents[0].icon);
        assert!(icon.exists());
    }

    #[test]
    fn icons_survive_failed_saves_and_shared_references() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("source.png");
        std::fs::write(&source, "first").unwrap();
        let icons = dir.path().join("icons");
        let first = AppConfig::copy_icon_into(&source, &icons)
            .unwrap()
            .keep()
            .unwrap();
        std::fs::write(&source, "second").unwrap();
        let second = AppConfig::copy_icon_into(&source, &icons).unwrap();
        assert_ne!(first, second.to_path_buf());
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "first");
        let path = dir.path().join("config.json");
        let mut cfg = AppConfig::default();
        let saved = ConfigSaveState::default();
        cfg.agents[0].icon = Some(first.display().to_string());
        cfg.agents[1].icon = Some(source.display().to_string());
        cfg.profiles[0].ides[0].icon = cfg.agents[0].icon.clone();
        cfg.snapshot().unwrap().write_to(&path, &saved).unwrap();
        cfg.agents[0].icon = None;
        cfg.agents[1].icon = None;
        cfg.snapshot().unwrap().write_to(&path, &saved).unwrap();
        assert!(first.exists() && source.exists());
        cfg.profiles[0].ides[0].icon = None;
        assert!(cfg.snapshot().unwrap().write_to(&icons, &saved).is_err());
        assert!(first.exists());
        cfg.snapshot().unwrap().write_to(&path, &saved).unwrap();
        assert!(!first.exists());
        assert!(source.exists() && second.exists());
    }

    #[test]
    fn config_normalized_profile_ids_lowercase_on_load() {
        let mut p = LanguageProfile {
            id: "DOTNET".to_string(),
            display_name: ".NET".to_string(),
            file_extension: ".sln".to_string(),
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
        };
        p.id = p.id.trim().to_lowercase();
        assert_eq!(p.id, "dotnet");
    }

    #[test]
    fn config_try_load_invalid_json_returns_error() {
        let bad = r#"{"roots": "invalid", "max_depth": "bad"}"#;
        let res: Result<AppConfig, _> = serde_json::from_str(bad);
        assert!(res.is_err());
    }

    #[test]
    fn theme_serde_variants() {
        // ensure all themes roundtrip
        for theme in Theme::all() {
            let s = serde_json::to_string(&theme).unwrap();
            let d: Theme = serde_json::from_str(&s).unwrap();
            assert_eq!(theme, d);
        }
    }

    #[test]
    fn ide_no_args_returns_empty() {
        let mut ide = IdeConfig {
            id: "test".to_string(),
            display_name: "Test".to_string(),
            program: "code".to_string(),
            args: vec!["{file}".to_string()],
            command: None,
            use_shell: false,
            allow_unsafe: false,
            no_args: true,

            icon: None,
        };
        assert!(ide.effective_args().is_empty());
        ide.no_args = false;
        assert_eq!(ide.effective_args(), vec!["{file}"]);
        // Serie roundtrip with true
        ide.no_args = true;
        ide.args = vec!["should be ignored".to_string()];
        assert!(ide.effective_args().is_empty());
        let json = serde_json::to_string(&ide).unwrap();
        let de: IdeConfig = serde_json::from_str(&json).unwrap();
        assert!(de.no_args);
    }

    #[test]
    fn dotnet_vscode_default_is_dot() {
        let p = default_dotnet_profile();
        let vscode = p.ides.iter().find(|i| i.id == "vscode").unwrap();
        assert_eq!(vscode.args, vec![".".to_string()]);
        assert!(!vscode.no_args);
    }

    #[test]
    fn branch_limit_default_and_clamp() {
        assert_eq!(default_branch_limit(), 200);
        let cfg = AppConfig::default();
        assert_eq!(cfg.branch_display_limit, 200);
        // Clamp via try_load logic: simulate validation
        let mut cfg2 = AppConfig {
            branch_display_limit: 10,
            ..Default::default()
        };
        if cfg2.branch_display_limit < 50 {
            cfg2.branch_display_limit = 50;
        }
        assert_eq!(cfg2.branch_display_limit, 50);
        cfg2.branch_display_limit = 1000;
        if cfg2.branch_display_limit > 500 {
            cfg2.branch_display_limit = 500;
        }
        assert_eq!(cfg2.branch_display_limit, 500);
    }

    #[test]
    fn profile_visible_ides_filters_and_orders() {
        let mut p = LanguageProfile {
            id: "test".to_string(),
            display_name: "Test".to_string(),
            file_extension: ".txt".to_string(),
            file_pattern: None,
            max_scan_depth: 3,
            ides: vec![
                IdeConfig {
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
                IdeConfig {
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
                IdeConfig {
                    id: "c".to_string(),
                    display_name: "C".to_string(),
                    program: "c".to_string(),
                    args: vec![],
                    command: None,
                    use_shell: false,
                    allow_unsafe: false,
                    no_args: false,

                    icon: None,
                },
            ],
            default_ide_id: None,
            ide_order: vec!["c".to_string(), "a".to_string(), "b".to_string()],
            hidden_ide_ids: vec!["a".to_string()],
            hidden_agent_ids: vec![],
            agent_order: vec![],
            show_shell: true,
            show_explorer: true,
            config_selectors: Vec::new(),
        };
        let visible = p.visible_ides();
        // a is hidden, so only c and b in order c,b
        assert_eq!(visible.len(), 2);
        assert_eq!(visible[0].id, "c");
        assert_eq!(visible[1].id, "b");
        // show flags
        assert!(p.show_shell);
        p.show_shell = false;
        assert!(!p.show_shell);
    }

    #[test]
    fn profile_filtered_agents_per_profile() {
        let cfg = AppConfig::default();
        let p = LanguageProfile {
            id: "test".to_string(),
            display_name: "Test".to_string(),
            file_extension: ".txt".to_string(),
            file_pattern: None,
            max_scan_depth: 3,
            ides: vec![],
            default_ide_id: None,
            ide_order: vec![],
            hidden_ide_ids: vec![],
            hidden_agent_ids: vec!["codex".to_string()],
            agent_order: vec!["gemini".to_string(), "claude".to_string()],
            show_shell: true,
            show_explorer: true,
            config_selectors: Vec::new(),
        };
        let active = vec![
            "claude".to_string(),
            "codex".to_string(),
            "gemini".to_string(),
        ];
        let filtered = p.filtered_agents(&cfg.agents, &active);
        // codex hidden, so only gemini, claude in order gemini,claude
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].id, "gemini");
        assert_eq!(filtered[1].id, "claude");
    }

    #[test]
    fn language_profile_default_icon_flags() {
        let p = default_dotnet_profile();
        assert!(p.show_shell);
        assert!(p.show_explorer);
        assert!(p.hidden_ide_ids.is_empty());
        assert!(p.ide_order.is_empty());
    }

    #[test]
    fn config_selector_default_and_serde() {
        let sel = ConfigSelector {
            id: "db".into(),
            display_name: "Datenbank".into(),
            file_path: "App.config".into(),
            key: "Database".into(),
            key_attribute: "key".into(),
            value_attribute: "value".into(),
            kind: XmlSelectorKind::AddKeyValue,
            options: vec![ConfigOption {
                value: "dev".into(),
                label: "Dev".into(),
            }],
            allow_custom: false,
        };
        let json = serde_json::to_string(&sel).unwrap();
        let de: ConfigSelector = serde_json::from_str(&json).unwrap();
        assert_eq!(de.id, "db");
    }
    #[test]
    fn profile_has_config_selectors_empty_by_default() {
        let cfg = AppConfig::default();
        assert!(cfg.get_active_profile().config_selectors.is_empty());
    }

    #[test]
    fn autostart_serde_roundtrip() {
        let mut cfg = AppConfig::default();
        assert!(!cfg.autostart);
        cfg.autostart = true;
        let json = serde_json::to_string(&cfg).unwrap();
        assert!(json.contains("autostart"));
        let de: AppConfig = serde_json::from_str(&json).unwrap();
        assert!(de.autostart);
        let cfg2 = AppConfig {
            autostart: false,
            ..Default::default()
        };
        let json2 = serde_json::to_string(&cfg2).unwrap();
        let de2: AppConfig = serde_json::from_str(&json2).unwrap();
        assert!(!de2.autostart);
    }

    #[test]
    fn autostart_migration_v10_defaults_false() {
        // v10 config ohne autostart-Feld -> serde default false
        let json = r#"{"roots":[],"max_depth":2,"config_version":10}"#;
        let cfg: AppConfig = serde_json::from_str(json).unwrap();
        assert!(!cfg.autostart);
        assert_eq!(cfg.config_version, 10);
    }

    #[test]
    fn sort_mode_default_is_last_used() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.main_sort_mode, RepoSortMode::LastUsed);
        assert_eq!(cfg.config_version, default_config_version());
    }

    #[test]
    fn sort_mode_serde_roundtrip_snake_case() {
        for mode in [RepoSortMode::Name, RepoSortMode::LastUsed] {
            let json = serde_json::to_string(&mode).unwrap();
            let de: RepoSortMode = serde_json::from_str(&json).unwrap();
            assert_eq!(mode, de);
        }
        assert!(serde_json::to_string(&RepoSortMode::LastUsed)
            .unwrap()
            .contains("last_used"));
        assert!(serde_json::to_string(&RepoSortMode::Name)
            .unwrap()
            .contains("name"));
    }

    #[test]
    fn sort_mode_migration_v11_defaults_last_used() {
        // v11 config ohne main_sort_mode-Feld -> serde default LastUsed
        let json = r#"{"roots":[],"max_depth":2,"config_version":11}"#;
        let cfg: AppConfig = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.main_sort_mode, RepoSortMode::LastUsed);
        assert_eq!(cfg.config_version, 11);
    }

    #[test]
    fn auto_fetch_default_is_10_and_zero_means_off() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.auto_fetch_interval_min, 10);
        // serde default bei fehlendem Feld (v12-Config)
        let json = r#"{"roots":[],"max_depth":2,"config_version":12}"#;
        let old: AppConfig = serde_json::from_str(json).unwrap();
        assert_eq!(old.auto_fetch_interval_min, 10);
        // 0 bleibt 0 (aus), kein Clamp auf Default
        let json_off =
            r#"{"roots":[],"max_depth":2,"config_version":13,"auto_fetch_interval_min":0}"#;
        let off: AppConfig = serde_json::from_str(json_off).unwrap();
        assert_eq!(off.auto_fetch_interval_min, 0);
        // Roundtrip
        let json_rt = serde_json::to_string(&cfg).unwrap();
        let rt: AppConfig = serde_json::from_str(&json_rt).unwrap();
        assert_eq!(rt.auto_fetch_interval_min, 10);
    }

    #[test]
    fn tray_icon_theme_default_is_dark_and_roundtrips() {
        // RED: Tray-Icon soll konfigurierbar Dark/Light sein, Default Dark (bisheriges Weiß-Icon).
        let cfg = AppConfig::default();
        assert_eq!(cfg.tray_icons.icon_theme, TrayIconTheme::Dark);
        for theme in [TrayIconTheme::Dark, TrayIconTheme::Light] {
            let json = serde_json::to_string(&theme).unwrap();
            let de: TrayIconTheme = serde_json::from_str(&json).unwrap();
            assert_eq!(theme, de);
        }
        // Alte Config ohne Feld (v13) muss auf Dark fallen (kein Breaking Change).
        let json_old = r#"{"roots":[],"max_depth":2,"config_version":13}"#;
        let old: AppConfig = serde_json::from_str(json_old).unwrap();
        assert_eq!(old.tray_icons.icon_theme, TrayIconTheme::Dark);
    }

    // --- Merge Requests (v15) ---
    #[test]
    fn mr_config_defaults() {
        let mr = MrConfig::default();
        assert_eq!(mr.glab_program, "glab");
        assert_eq!(mr.refresh_interval_min, 3);
        assert!(!mr.show_uninvolved_default);
        assert!(mr.ignore_bot_approvals);
        assert_eq!(mr.approval_goal, 2);
        assert!(mr.include_nonlocal);
        assert!(mr.excluded_projects.is_empty());
        assert!(mr.extra_hosts.is_empty());
        assert!(mr.host_aliases.is_empty());
        assert_eq!(mr.review_root, None);
        assert_eq!(mr.after_checkout_default, AfterCheckoutPref::LastUsed);
        // Mockup K1: Vorbelegung = aktiver Standard-Agent (Claude Code)
        assert_eq!(
            mr.after_checkout_last,
            AfterAction::Agent("claude".to_string())
        );
        let cfg = AppConfig::default();
        assert_eq!(cfg.merge_requests, mr);
        assert_eq!(cfg.config_version, default_config_version());
    }

    #[test]
    fn mr_config_remember_after_checkout() {
        // K1: letzte Wahl „Danach öffnen“ merken; nur eine Änderung speichert.
        let mut mr = MrConfig::default();
        assert!(!mr.remember_after_checkout(&AfterAction::Agent("claude".to_string())));
        assert!(mr.remember_after_checkout(&AfterAction::Shell));
        assert_eq!(mr.after_checkout_last, AfterAction::Shell);
        assert!(!mr.remember_after_checkout(&AfterAction::Shell));
        // Feste Vorbelegung bleibt unberührt
        mr.after_checkout_default = AfterCheckoutPref::Fixed(AfterAction::Ide);
        assert!(mr.remember_after_checkout(&AfterAction::Nothing));
        assert_eq!(
            mr.after_checkout_default,
            AfterCheckoutPref::Fixed(AfterAction::Ide)
        );
        assert_eq!(mr.after_checkout_last, AfterAction::Nothing);
    }

    #[test]
    fn mr_config_v14_json_without_field_uses_defaults() {
        // v14 config ohne merge_requests-Feld -> serde default
        let json = r#"{"roots":[],"max_depth":2,"config_version":14}"#;
        let cfg: AppConfig = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.merge_requests, MrConfig::default());
        assert_eq!(cfg.config_version, 14);
    }

    #[test]
    fn mr_config_empty_object_uses_defaults() {
        let json = r#"{"roots":[],"max_depth":2,"config_version":15,"merge_requests":{}}"#;
        let cfg: AppConfig = serde_json::from_str(json).unwrap();
        let mr = &cfg.merge_requests;
        assert_eq!(mr.glab_program, "glab");
        assert_eq!(mr.refresh_interval_min, 3);
        assert!(mr.ignore_bot_approvals);
        assert!(mr.include_nonlocal);
        assert_eq!(*mr, MrConfig::default());
        // Teilweise gesetzt: Rest bleibt Default, 0 (aus) bleibt 0
        let json_part = r#"{"roots":[],"max_depth":2,"merge_requests":{"refresh_interval_min":0,"host_aliases":[{"from":"ssh.example.com"}]}}"#;
        let part: AppConfig = serde_json::from_str(json_part).unwrap();
        assert_eq!(part.merge_requests.refresh_interval_min, 0);
        assert_eq!(part.merge_requests.glab_program, "glab");
        assert_eq!(part.merge_requests.host_aliases[0].to, "");
    }

    #[test]
    fn mr_config_unknown_after_checkout_keeps_rest_of_config() {
        // Unbekannte Enum-Werte (Handedit, neuere Version) fallen einzeln auf den
        // Default zurück — Roots und übrige MR-Felder bleiben erhalten.
        let json = r#"{"roots":["C:\\Dev"],"max_depth":3,"config_version":15,
            "merge_requests":{"refresh_interval_min":7,
            "after_checkout_default":{"fixed":"terminal"},
            "after_checkout_last":"bogus"}}"#;
        let cfg: AppConfig = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.roots, vec![PathBuf::from(r"C:\Dev")]);
        assert_eq!(cfg.max_depth, 3);
        assert_eq!(cfg.merge_requests.refresh_interval_min, 7);
        assert_eq!(
            cfg.merge_requests.after_checkout_default,
            AfterCheckoutPref::LastUsed
        );
        assert_eq!(
            cfg.merge_requests.after_checkout_last,
            MrConfig::default().after_checkout_last
        );
        // null bzw. falscher Typ ebenso
        let json_null = r#"{"roots":[],"max_depth":2,"merge_requests":{"after_checkout_default":null,"after_checkout_last":{"agent":42}}}"#;
        let n: AppConfig = serde_json::from_str(json_null).unwrap();
        assert_eq!(n.merge_requests, MrConfig::default());
        // Gültige Werte gehen weiterhin durch
        let json_ok = r#"{"roots":[],"max_depth":2,"merge_requests":{"after_checkout_default":{"fixed":"ide"},"after_checkout_last":{"agent":"codex"}}}"#;
        let ok: AppConfig = serde_json::from_str(json_ok).unwrap();
        assert_eq!(
            ok.merge_requests.after_checkout_default,
            AfterCheckoutPref::Fixed(AfterAction::Ide)
        );
        assert_eq!(
            ok.merge_requests.after_checkout_last,
            AfterAction::Agent("codex".to_string())
        );
    }

    #[test]
    fn mr_config_old_api_protocols_still_loads() {
        // Früher dokumentiert: `api_protocols` (Protokoll je Host). Das
        // Protokoll steht in der glab-Config; alte Dateien laden weiter, das
        // Feld entfällt beim nächsten Speichern.
        let json = r#"{"roots":["C:\\Dev"],"max_depth":3,"config_version":15,
            "merge_requests":{"refresh_interval_min":7,
            "extra_hosts":["gitlab.local:8443"],
            "api_protocols":[{"host":"gitlab.local:8443","protocol":"http"}],
            "review_root":"C:\\Dev\\Reviews"}}"#;
        let mut cfg: AppConfig = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.roots, vec![PathBuf::from(r"C:\Dev")]);
        let mr = &cfg.merge_requests;
        assert_eq!(mr.refresh_interval_min, 7);
        assert_eq!(mr.extra_hosts, vec!["gitlab.local:8443".to_string()]);
        assert_eq!(mr.review_root.as_deref(), Some(r"C:\Dev\Reviews"));
        assert!(!cfg.merge_requests.normalize());
        let saved = serde_json::to_string(&cfg).unwrap();
        assert!(!saved.contains("api_protocols"), "{saved}");
    }

    #[test]
    fn mr_config_serde_roundtrip() {
        let mr = MrConfig {
            glab_program: r"C:\Tools\glab.exe".to_string(),
            refresh_interval_min: 15,
            show_uninvolved_default: true,
            ignore_bot_approvals: false,
            approval_goal: 3,
            include_nonlocal: false,
            excluded_projects: vec!["gitlab.example.com/group/app".to_string()],
            extra_hosts: vec!["gitlab.local:8443".to_string()],
            host_aliases: vec![HostAlias {
                from: "ssh.gitlab.local".to_string(),
                to: "gitlab.local:8443".to_string(),
            }],
            review_root: Some(r"C:\Dev\Reviews".to_string()),
            after_checkout_default: AfterCheckoutPref::Fixed(AfterAction::Shell),
            after_checkout_last: AfterAction::Agent("codex".to_string()),
            notify: false,
        };
        let json = serde_json::to_string(&mr).unwrap();
        let de: MrConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(de, mr);
        // JSON-Form der Enums (snake_case, extern getaggt)
        assert!(json.contains(r#""after_checkout_default":{"fixed":"shell"}"#));
        assert!(json.contains(r#""after_checkout_last":{"agent":"codex"}"#));
        for action in [
            AfterAction::Agent("claude".to_string()),
            AfterAction::Shell,
            AfterAction::Explorer,
            AfterAction::Ide,
            AfterAction::Nothing,
        ] {
            let pref = AfterCheckoutPref::Fixed(action);
            let s = serde_json::to_string(&pref).unwrap();
            let back: AfterCheckoutPref = serde_json::from_str(&s).unwrap();
            assert_eq!(back, pref);
        }
        assert_eq!(
            serde_json::to_string(&AfterCheckoutPref::LastUsed).unwrap(),
            r#""last_used""#
        );
        // Über AppConfig
        let cfg = AppConfig {
            merge_requests: mr.clone(),
            ..Default::default()
        };
        let cfg_json = serde_json::to_string(&cfg).unwrap();
        let cfg_de: AppConfig = serde_json::from_str(&cfg_json).unwrap();
        assert_eq!(cfg_de.merge_requests, mr);
    }

    #[test]
    fn mr_config_normalize_clamps_interval_and_program() {
        let mut mr = MrConfig {
            refresh_interval_min: 61,
            glab_program: String::new(),
            ..Default::default()
        };
        assert!(mr.normalize());
        assert_eq!(mr.refresh_interval_min, 60);
        assert_eq!(mr.glab_program, "glab");

        let mut big = MrConfig {
            refresh_interval_min: 1000,
            glab_program: "   ".to_string(),
            ..Default::default()
        };
        assert!(big.normalize());
        assert_eq!(big.refresh_interval_min, 60);
        assert_eq!(big.glab_program, "glab");

        let mut goal = MrConfig {
            approval_goal: 99,
            ..Default::default()
        };
        assert!(goal.normalize());
        assert_eq!(goal.approval_goal, MAX_APPROVAL_GOAL);
        for v in [0, MAX_APPROVAL_GOAL] {
            let mut ok = MrConfig {
                approval_goal: v,
                ..Default::default()
            };
            assert!(!ok.normalize());
        }

        // 0 = aus und 60 bleiben unverändert
        for v in [0, 60] {
            let mut ok = MrConfig {
                refresh_interval_min: v,
                ..Default::default()
            };
            assert!(!ok.normalize());
            assert_eq!(ok.refresh_interval_min, v);
        }

        // Programmpfad wird nur getrimmt, nicht kleingeschrieben
        let mut path = MrConfig {
            glab_program: r"  C:\Tools\GLab.exe ".to_string(),
            ..Default::default()
        };
        assert!(path.normalize());
        assert_eq!(path.glab_program, r"C:\Tools\GLab.exe");
    }

    #[test]
    fn mr_config_normalize_lists_lowercase_sorted_dedup() {
        let mut mr = MrConfig {
            excluded_projects: vec![
                "GitLab.example.com/Group/B".to_string(),
                "gitlab.example.com/group/a".to_string(),
                " gitlab.example.com/group/b ".to_string(),
                "".to_string(),
                "  ".to_string(),
            ],
            extra_hosts: vec![
                "Gitlab.Local:8443".to_string(),
                "gitlab.local:8443".to_string(),
                "a.example.com".to_string(),
                " ".to_string(),
            ],
            host_aliases: vec![
                HostAlias {
                    from: "SSH.Gitlab.Local".to_string(),
                    to: "Gitlab.Local:8443".to_string(),
                },
                HostAlias {
                    from: "a-ssh.example.com".to_string(),
                    to: "a.example.com".to_string(),
                },
                // doppeltes `from`: der erste Eintrag gewinnt
                HostAlias {
                    from: "ssh.gitlab.local".to_string(),
                    to: "other.example.com".to_string(),
                },
                // unvollständig -> entfernt
                HostAlias {
                    from: "x.example.com".to_string(),
                    to: " ".to_string(),
                },
                HostAlias {
                    from: "".to_string(),
                    to: "a.example.com".to_string(),
                },
            ],
            ..Default::default()
        };
        assert!(mr.normalize());
        assert_eq!(
            mr.excluded_projects,
            vec![
                "gitlab.example.com/group/a".to_string(),
                "gitlab.example.com/group/b".to_string(),
            ]
        );
        assert_eq!(
            mr.extra_hosts,
            vec!["a.example.com".to_string(), "gitlab.local:8443".to_string()]
        );
        assert_eq!(
            mr.host_aliases,
            vec![
                HostAlias {
                    from: "a-ssh.example.com".to_string(),
                    to: "a.example.com".to_string(),
                },
                HostAlias {
                    from: "ssh.gitlab.local".to_string(),
                    to: "gitlab.local:8443".to_string(),
                },
            ]
        );
        // Zweiter Lauf ändert nichts mehr
        assert!(!mr.normalize());
    }

    #[test]
    fn mr_config_normalize_review_root() {
        let mut blank = MrConfig {
            review_root: Some("   ".to_string()),
            ..Default::default()
        };
        assert!(blank.normalize());
        assert_eq!(blank.review_root, None);

        let mut padded = MrConfig {
            review_root: Some(r" C:\Dev\Reviews ".to_string()),
            ..Default::default()
        };
        assert!(padded.normalize());
        assert_eq!(padded.review_root, Some(r"C:\Dev\Reviews".to_string()));
    }

    #[test]
    fn mr_config_normalize_returns_false_when_unchanged() {
        let mut mr = MrConfig::default();
        assert!(!mr.normalize());
        assert_eq!(mr, MrConfig::default());
        let mut sorted = MrConfig {
            excluded_projects: vec!["a.example.com/x".to_string(), "b.example.com/y".to_string()],
            extra_hosts: vec!["gitlab.local".to_string()],
            review_root: Some(r"C:\Dev\Reviews".to_string()),
            ..Default::default()
        };
        let before = sorted.clone();
        assert!(!sorted.normalize());
        assert_eq!(sorted, before);
    }

    #[test]
    fn ai_full_paths_persists_and_defaults_to_folder_names() {
        let cfg = AppConfig {
            ai_full_paths: true,
            ..Default::default()
        };
        let mut value = serde_json::to_value(cfg).unwrap();
        assert!(
            serde_json::from_value::<AppConfig>(value.clone())
                .unwrap()
                .ai_full_paths
        );
        value.as_object_mut().unwrap().remove("ai_full_paths");
        assert!(
            !serde_json::from_value::<AppConfig>(value)
                .unwrap()
                .ai_full_paths
        );
        assert!(!AppConfig::default().ai_full_paths);
    }

    #[test]
    fn claude_notify_defaults_on_for_old_configs() {
        let cfg = AppConfig::default();
        assert!(cfg.claude_notify);
        let mut value = serde_json::to_value(&cfg).unwrap();
        value.as_object_mut().unwrap().remove("claude_notify");
        let old: AppConfig = serde_json::from_value(value).unwrap();
        assert!(old.claude_notify);
    }

    #[test]
    fn claude_default_dir_only_absolute_and_serde_default() {
        let mut cfg = AppConfig::default();
        assert_eq!(cfg.claude_default_dir_path(), None);
        cfg.claude_default_dir = Some("relative".to_string());
        assert_eq!(cfg.claude_default_dir_path(), None);
        let abs = if cfg!(windows) {
            "C:\\dev\\play"
        } else {
            "/dev/play"
        };
        cfg.claude_default_dir = Some(format!(" {abs} "));
        assert_eq!(cfg.claude_default_dir_path(), Some(PathBuf::from(abs)));
        let json = serde_json::to_string(&cfg).unwrap();
        assert!(json.contains("claude_default_dir"));
        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
        value.as_object_mut().unwrap().remove("claude_default_dir");
        let old: AppConfig = serde_json::from_value(value).unwrap();
        assert_eq!(old.claude_default_dir, None);
    }

    fn folder_file(path: &str, content: &str) -> FolderFile {
        FolderFile {
            path: path.to_string(),
            content: content.to_string(),
        }
    }

    #[test]
    fn folder_files_concurrent_sessions_see_complete_templates() {
        let dir = tempfile::tempdir().unwrap();
        let files = [folder_file(
            "config/local/dev.xml",
            &"x".repeat(1024 * 1024),
        )];
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            let workers: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        let result = write_folder_files(&files, dir.path());
                        assert!(result.failed.is_empty(), "{:?}", result.failed);
                        let path = dir.path().join(&files[0].path);
                        assert!(std::fs::read_to_string(path).unwrap() == files[0].content);
                        result.written.len()
                    })
                })
                .collect();
            let writes: usize = workers.into_iter().map(|w| w.join().unwrap()).sum();
            assert_eq!(writes, 1);
        });
    }

    #[test]
    fn folder_files_written_only_when_missing() {
        let dir = tempfile::tempdir().unwrap();
        let files = [
            folder_file("dev_config.xml", "<vorlage/>"),
            folder_file("config/local.json", "{}"),
            folder_file("  ", "leer: übersprungen"),
        ];
        let missing = dir.path().join("fehlt");
        let res = write_folder_files(&files, &missing);
        assert_eq!(res.failed.len(), 2, "Ordner fehlt");
        let res = write_folder_files(&files, dir.path());
        assert_eq!(res.written, ["dev_config.xml", "config/local.json"]);
        assert!(res.failed.is_empty());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("config/local.json")).unwrap(),
            "{}"
        );
        std::fs::write(dir.path().join("dev_config.xml"), "<eigen/>").unwrap();
        let res = write_folder_files(&files, dir.path());
        assert!(res.written.is_empty());
        assert!(res.failed.is_empty());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("dev_config.xml")).unwrap(),
            "<eigen/>"
        );
    }

    #[cfg(unix)]
    #[test]
    fn folder_files_reject_parent_link_outside_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("config")).unwrap();
        let files = [folder_file("config/local/dev.xml", "template")];
        let result = write_folder_files(&files, dir.path());
        assert!(!outside.path().join("local").exists());
        assert_eq!(result.failed.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn folder_files_skip_existing_dangling_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("missing.xml");
        std::os::unix::fs::symlink(&target, dir.path().join("dev.xml")).unwrap();
        let result = write_folder_files(&[folder_file("dev.xml", "template")], dir.path());
        assert!(!target.exists());
        assert_eq!(result, FolderFilesResult::default());
    }

    #[test]
    fn folder_file_rejects_paths_outside() {
        let dir = Path::new("/work/repo");
        assert_eq!(folder_file("../x", "").target(dir), None);
        assert_eq!(folder_file("/etc/x", "").target(dir), None);
        assert_eq!(folder_file("", "").target(dir), None);
        #[cfg(windows)]
        for path in ["./D:/config/a", "config/D:dev.xml"] {
            assert_eq!(folder_file(path, "").target(dir), None);
        }
        assert_eq!(
            folder_file("./a/b.txt", "").target(dir),
            Some(dir.join("a").join("b.txt"))
        );
    }

    #[test]
    fn folder_files_serde_default() {
        let mut cfg = AppConfig::default();
        cfg.folder_files.push(folder_file("a.txt", "x"));
        let json = serde_json::to_string(&cfg).unwrap();
        let back: AppConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back.folder_files, cfg.folder_files);
        let mut value = serde_json::to_value(&cfg).unwrap();
        value.as_object_mut().unwrap().remove("folder_files");
        let old: AppConfig = serde_json::from_value(value).unwrap();
        assert!(old.folder_files.is_empty());
    }

    #[test]
    fn worktree_root_dir_only_absolute_and_serde_default() {
        let mut cfg = AppConfig::default();
        assert_eq!(cfg.worktree_root_dir(), None);
        cfg.worktree_root = Some("  relative/dir ".to_string());
        assert_eq!(cfg.worktree_root_dir(), None);
        let abs = if cfg!(windows) { "C:\\wt\\" } else { "/wt/" };
        cfg.worktree_root = Some(format!(" {abs} "));
        let dir = cfg.worktree_root_dir().expect("absolut");
        assert!(dir.is_absolute());
        assert!(dir.ends_with("wt"));
        // Alte Configs ohne Feld laden mit `None`, neue speichern es mit
        let json = serde_json::to_string(&cfg).unwrap();
        assert!(json.contains("worktree_root"));
        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
        value.as_object_mut().unwrap().remove("worktree_root");
        let old: AppConfig = serde_json::from_value(value).unwrap();
        assert_eq!(old.worktree_root, None);
    }
}
