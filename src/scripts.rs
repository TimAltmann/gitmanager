//! Persönliche Kartendefinitionen und flüchtige Werte der aktuellen Sitzung.
pub mod runner;

use crate::i18n::{tr, tr_fmt, Language};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Script {
    pub id: u64,
    pub name: String,
    pub path: String,
    pub params: Vec<Parameter>,
    pub confirm: bool,
    pub warning: String,
    pub follow: Option<Follow>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parameter {
    pub label: String,
    pub name: String,
    pub kind: ParamKind,
    pub default: String,
    #[serde(default)]
    pub choices: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamKind {
    #[default]
    Text,
    Choice,
    Fixed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Follow {
    pub card: u64,
    pub from: String,
    pub to: String,
}

/// Nach manuellen Änderungen darf eine Karte nie auf die Eingaben, Aktionen
/// oder Ergebnisse einer zweiten Karte zugreifen. Null steht für neue Entwürfe.
pub fn normalize_ids(cards: &mut [Script]) -> bool {
    let mut ids = HashSet::new();
    let mut ambiguous = HashSet::new();
    let mut repair = Vec::new();
    for (i, card) in cards.iter().enumerate() {
        if card.id == 0 || !ids.insert(card.id) {
            ambiguous.insert(card.id);
            repair.push(i);
        }
    }
    let mut changed = !repair.is_empty();
    for card in &mut *cards {
        if card
            .follow
            .as_ref()
            .is_some_and(|f| !ids.contains(&f.card) || ambiguous.contains(&f.card))
        {
            card.follow = None;
            changed = true;
        }
    }
    let available = (1..).filter(|id| !ids.contains(id));
    for (index, id) in repair.into_iter().zip(available) {
        cards[index].id = id;
    }
    changed
}

fn valid_script_path(path: &Path) -> bool {
    #[cfg(windows)]
    if !matches!(
        path.components().next(),
        Some(std::path::Component::Prefix(prefix)) if matches!(prefix.kind(), std::path::Prefix::Disk(_))
    ) {
        return false;
    }
    path.is_absolute()
        && !path.as_os_str().as_encoded_bytes().starts_with(b"//")
        && path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("ps1"))
}

// PowerShell erkennt neben '-' auch diese Unicode-Striche als Parameterschalter.
fn valid_value(value: &str) -> bool {
    !value.trim().is_empty()
        && !value.trim_start().starts_with(['-', '–', '—', '―'])
        && !value.chars().any(char::is_control)
}

impl Parameter {
    fn check(&self, value: &str, lang: Language) -> Result<(), String> {
        let key = if !valid_value(value) {
            "script_invalid_value"
        } else if self.kind == ParamKind::Choice && !self.choices.iter().any(|c| c == value) {
            "script_invalid_choice"
        } else if self.kind == ParamKind::Fixed && value != self.default {
            "script_invalid_inputs"
        } else {
            return Ok(());
        };
        Err(tr_fmt(lang, key, &[&self.label]))
    }
}

impl Script {
    pub fn defaults(&self) -> Vec<String> {
        self.params.iter().map(|p| p.default.clone()).collect()
    }

    fn index(&self, name: &str) -> Option<usize> {
        self.params.iter().position(|p| p.name == name)
    }

    pub fn validate(&self, cards: &[Script], lang: Language) -> Result<(), String> {
        if self.name.trim().is_empty() || !valid_script_path(Path::new(&self.path)) {
            return Err(tr(lang, "script_invalid_card"));
        }
        if self.confirm && self.warning.trim().is_empty() {
            return Err(tr(lang, "script_invalid_warning"));
        }
        let mut names = HashSet::new();
        for p in &self.params {
            if p.label.trim().is_empty() {
                return Err(tr(lang, "script_invalid_label"));
            }
            if p.name.is_empty()
                || p.name.starts_with(|c: char| c.is_ascii_digit())
                || !p
                    .name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
                || !names.insert(p.name.to_ascii_lowercase())
            {
                return Err(tr(lang, "script_invalid_name"));
            }
            if p.kind == ParamKind::Choice {
                let mut seen = HashSet::new();
                if p.choices.iter().any(|s| !valid_value(s) || !seen.insert(s)) {
                    return Err(tr_fmt(lang, "script_invalid_choices", &[&p.label]));
                }
            }
            p.check(&p.default, lang)?;
        }
        if let Some(link) = &self.follow {
            let valid = cards.iter().any(|target| {
                target.id == link.card
                    && target.id != self.id
                    && target
                        .params
                        .iter()
                        .any(|p| p.name == link.to && p.kind != ParamKind::Fixed)
            });
            if self.index(&link.from).is_none() || !valid {
                return Err(tr(lang, "script_invalid_link"));
            }
        }
        Ok(())
    }

    pub fn validate_values(&self, values: &[String], lang: Language) -> Result<(), String> {
        if self.params.len() != values.len() {
            return Err(tr(lang, "script_invalid_inputs"));
        }
        for (p, value) in self.params.iter().zip(values) {
            p.check(value, lang)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Running,
    Success,
    Failed,
}

pub struct Run {
    pub state: Status,
    pub started: chrono::DateTime<chrono::Local>,
    pub duration: Duration,
    pub values: Vec<(String, String)>,
    pub progress: Option<u8>,
    pub output: String,
    pub can_follow: bool,
}

/// Exakt dieselben Werte gehen an Bestätigung, Anzeige und Prozess.
pub struct Invocation {
    pub script: Script,
    pub values: Vec<String>,
}

#[derive(Default)]
pub struct Deck {
    pub inputs: HashMap<u64, Vec<String>>,
    pub last: HashMap<u64, Run>,
    pub active: Option<u64>,
    pub focus: Option<u64>,
}

impl Deck {
    pub fn values_mut(&mut self, card: &Script) -> &mut Vec<String> {
        self.inputs
            .entry(card.id)
            .or_insert_with(|| card.defaults())
    }

    pub fn snapshot(
        &mut self,
        cards: &[Script],
        id: u64,
        lang: Language,
    ) -> Result<Invocation, String> {
        if self.active.is_some() {
            return Err(tr(lang, "script_busy"));
        }
        let card = cards
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| tr(lang, "script_invalid_card"))?;
        card.validate(cards, lang)?;
        let values = self.values_mut(card).clone();
        card.validate_values(&values, lang)?;
        Ok(Invocation {
            script: card.clone(),
            values,
        })
    }

    pub fn begin(&mut self, snapshot: &Invocation) {
        let id = snapshot.script.id;
        self.active = Some(id);
        self.focus = Some(id);
        self.last.insert(
            id,
            Run {
                state: Status::Running,
                started: chrono::Local::now(),
                duration: Duration::ZERO,
                values: snapshot
                    .script
                    .params
                    .iter()
                    .zip(&snapshot.values)
                    .map(|(p, v)| (p.label.clone(), v.clone()))
                    .collect(),
                progress: None,
                output: String::new(),
                can_follow: false,
            },
        );
    }

    pub fn finish(&mut self, id: u64, success: bool, linked: bool) {
        let run = self.last.get_mut(&id).expect("active script");
        run.state = if success {
            Status::Success
        } else {
            Status::Failed
        };
        run.can_follow = success && linked;
        self.inputs.remove(&id);
        self.active = None;
    }

    pub fn invalidate(&mut self, cards: &[Script], id: u64) {
        self.inputs.remove(&id);
        for card in cards {
            if card.id == id || card.follow.as_ref().is_some_and(|f| f.card == id) {
                if let Some(run) = self.last.get_mut(&card.id) {
                    run.can_follow = false
                }
            }
        }
    }

    pub fn follow(&mut self, cards: &[Script], id: u64, lang: Language) -> Result<(), String> {
        let invalid = || tr(lang, "script_invalid_link");
        if self.active.is_some() {
            return Err(tr(lang, "script_busy"));
        }
        let run = self
            .last
            .get(&id)
            .filter(|r| r.can_follow && r.state == Status::Success)
            .ok_or_else(invalid)?;
        let source = cards.iter().find(|s| s.id == id).ok_or_else(invalid)?;
        let link = source.follow.as_ref().ok_or_else(invalid)?;
        let target = cards
            .iter()
            .find(|s| s.id == link.card)
            .ok_or_else(invalid)?;
        let from = source.index(&link.from).ok_or_else(invalid)?;
        let to = target.index(&link.to).ok_or_else(invalid)?;
        let value = &run.values.get(from).ok_or_else(invalid)?.1;
        let param = &target.params[to];
        if param.kind == ParamKind::Fixed {
            return Err(invalid());
        }
        param.check(value, lang)?;
        let selected = value.clone();
        self.values_mut(target)[to] = selected;
        self.focus = Some(target.id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;
    use Language::En;

    fn card() -> Script {
        Script {
            id: 1,
            name: "Report".into(),
            path: std::env::temp_dir()
                .join("Demo tool.ps1")
                .display()
                .to_string(),
            params: vec![Parameter {
                name: "Format".into(),
                label: "Format".into(),
                default: "PDF".into(),
                kind: ParamKind::Choice,
                choices: vec!["PDF".into(), "CSV".into()],
            }],
            ..Default::default()
        }
    }

    #[test]
    fn repaired_card_ids_keep_unambiguous_links_and_are_stable() {
        let mut cards = vec![card(), card(), card(), card(), card()];
        for (c, id) in cards.iter_mut().zip([1, 0, 3, 1, 4]) {
            c.id = id;
            c.follow = Some(Follow {
                card: 1,
                from: "Format".into(),
                to: "Format".into(),
            });
        }
        cards[1].follow.as_mut().unwrap().card = 3;
        cards[2].follow.as_mut().unwrap().card = 0;
        cards[4].follow.as_mut().unwrap().card = 2;
        assert!(normalize_ids(&mut cards));
        assert_eq!(cards.iter().map(|s| s.id).collect::<HashSet<_>>().len(), 5);
        assert!(cards.iter().all(|s| s.id != 0));
        assert_eq!(cards[0].id, 1);
        assert_eq!(cards[2].id, 3);
        assert_eq!(cards[4].id, 4);
        assert_eq!(cards[1].follow.as_ref().unwrap().card, 3);
        for i in [0, 2, 3, 4] {
            assert!(cards[i].follow.is_none());
        }
        assert!(!normalize_ids(&mut cards));
    }

    #[test]
    fn scripts_absent_in_old_configs_and_round_trip_locally() {
        let mut cfg: AppConfig =
            serde_json::from_str(r#"{"roots":[],"max_depth":2,"config_version":16}"#).unwrap();
        assert!(cfg.scripts.is_empty());
        cfg.scripts.push(card());
        let saved = serde_json::to_string(&cfg).unwrap();
        let restored: AppConfig = serde_json::from_str(&saved).unwrap();
        assert_eq!(restored.scripts, cfg.scripts);
    }

    #[test]
    fn rejects_invalid_definitions_and_out_of_list_arguments() {
        let mut s = card();
        assert_eq!(s.defaults(), ["PDF"]);
        assert!(s.validate(&[], En).is_ok());
        assert!(s.validate_values(&["CSV".into()], En).is_ok());
        assert!(s.validate_values(&["XLS".into()], En).is_err());
        assert!(s.validate_values(&[], En).is_err());
        s.params[0].default = "unknown".into();
        assert!(s.validate(&[], En).is_err());
        s.params[0].kind = ParamKind::Fixed;
        assert!(s.validate_values(&["CSV".into()], En).is_err());
        s.params[0].kind = ParamKind::Text;
        for invalid in ["", "  ", "-NoProfile", "—name", "a\0b"] {
            assert!(s.validate_values(&[invalid.into()], En).is_err());
        }
        assert!(s
            .validate_values(&["Grüße & hello; $data".into()], En)
            .is_ok());
        for name in ["-File", "", "a:b", "a b", "1abc"] {
            s.params[0].name = name.into();
            assert!(s.validate(&[], En).is_err());
        }
        s.params[0].name = "format".into();
        s.params.push(card().params.remove(0));
        assert!(s.validate(&[], En).is_err());
        s.params.clear();
        for path in [
            "relative.ps1",
            "//server/share/script.ps1",
            r"\\server\share\demo.ps1",
        ] {
            s.path = path.into();
            assert!(s.validate(&[], En).is_err());
        }
    }

    #[test]
    fn transfer_uses_run_value_and_preserves_other_target_inputs() {
        let mut source = card();
        let mut target = card();
        target.id = 2;
        target.name = "Follow".into();
        target.params.push(Parameter {
            name: "User".into(),
            label: "User".into(),
            default: "Alex".into(),
            ..Default::default()
        });
        source.follow = Some(Follow {
            card: 2,
            from: "Format".into(),
            to: "Format".into(),
        });
        let mut cards = vec![source, target];
        let mut deck = Deck::default();
        deck.values_mut(&cards[0])[0] = "CSV".into();
        deck.values_mut(&cards[1])[1] = "Kim".into();
        let snapshot = deck.snapshot(&cards, 1, En).unwrap();
        deck.begin(&snapshot);
        assert!(deck.snapshot(&cards, 2, En).is_err());
        assert!(deck.follow(&cards, 1, En).is_err());
        deck.finish(1, true, true);
        assert_eq!(deck.values_mut(&cards[0]), &["PDF"]);
        cards[1].params[0].choices.pop();
        assert!(deck.follow(&cards, 1, En).is_err());
        assert_eq!(deck.values_mut(&cards[1]), &["PDF", "Kim"]);
        cards[1].params[0].choices.push("CSV".into());
        deck.follow(&cards, 1, En).unwrap();
        assert_eq!(deck.focus, Some(2));
        assert_eq!(deck.values_mut(&cards[1]), &["CSV", "Kim"]);
        deck.invalidate(&cards, 2);
        assert!(deck.follow(&cards, 1, En).is_err());
        assert_eq!(deck.last[&1].state, Status::Success);
    }
}
