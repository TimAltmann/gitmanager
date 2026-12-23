# Umsetzungsplan für Skriptkarten

**Ziel** Lokale PowerShell-Skripte in [Variante C](../specs/2026-12-23-skriptkarten-design.md) konfigurieren, starten und ihren Lauf beobachten.

**Architektur** Die persönliche Konfiguration hält nur Definitionen. Eine Sitzung verwaltet Eingaben und Ergebnisse nach Karten-ID. Ein Hintergrundauftrag liefert Fortschritt und begrenzte Ausgabe an die App.

**Technik** Rust, egui 0.38, serde, mpsc, PowerShell.

## Rahmenbedingungen

- Keine privaten Daten, keine Skriptsuche im Repository, keine Shell-Befehlszeichenkette, keine Rechteerhöhung.
- UI ohne blockierende Zugriffe, Deutsch und Englisch, dieselbe Darstellung auch ohne Repository.
- Ein aktives Skript pro Instanz, kein automatisches Folgeskript, kein erzwungener Abbruch.

## Prüfschwerpunkte

1. Ältere Konfigurationen und offene Einstellungsentwürfe dürfen neue Karten nicht verlieren.
2. Leerzeichen, Umlaute und Sonderzeichen erhalten Argumentgrenzen.
3. Beide Ausgabekanäle bleiben auch bei langen Zeilen und langsamer UI begrenzt.
4. Ein geändertes Ziel oder ein veralteter Erfolg darf keine falschen Eingaben übernehmen.
5. Tray, Fenster und Update warten auf das Ende. Bei Fehler bleibt die Diagnose sichtbar.

### 1. Definitionen und Laufzustand

- [x] In `src/scripts.rs` und `src/config.rs` Tests für alte Config, ungültige Parameternamen, Festwerte, Vorgaben und Übergabe schreiben. `cargo test scripts` zeigt zunächst die fehlenden Typen.
- [x] `AppConfig.scripts: Vec<Script>` mit leerer Vorgabe und stabilen IDs ergänzen. `Script::validate(&self, cards: &[Script], lang: Language) -> Result<(), String>` und `Script::defaults(&self) -> Vec<String>` bereitstellen. `Deck` hält Sitzungseingaben und letzte Läufe. In `src/main.rs` registrieren.
- [x] `cargo test scripts` prüft alte Daten, Zurücksetzen nur der ausgeführten Karte, Übergabe nach Erfolg und Sperre nach Änderung.

### 2. Ausführung

- [x] In `src/scripts/runner.rs` Tests für Argumente, Fehlercodes, große Ausgaben, ungültige Fortschrittszeilen und Prozessende schreiben, zunächst rot prüfen.
- [x] `run(path: &Path, args: &[(String,String)], lang: Language, emit: impl FnMut(Event)) -> Result<i32, String>` für ein geprüftes lokales Skript mit `Event::Output(String)` und `Event::Progress(u8)` umsetzen.
- [x] `cargo test scripts::runner` mit künstlichen Daten ausführen. Echte Anwenderskripte bleiben unberührt.

### 3. Editor

- [x] Für `src/ui/scripts/editor.rs` Entwurf, Abbruch, Auswahl und Folgen testen. Mit `cargo test ui::scripts::editor` die Tests zunächst fehlschlagen lassen.
- [x] `Editor::new(script: Script)` und `show(&mut self, ui: &mut egui::Ui, lang: Language, cards: &[Script]) -> Option<EditAction>` mit validiertem Speichern, Dateiauswahl und bestätigtem Entfernen implementieren.
- [x] Tests für Bearbeitung und Parameterzuordnung in beiden Sprachen erneut ausführen.

### 4. Kartenansicht

- [x] Rendering leerer und gefüllter Ansichten sowie schmale und breite Fenster in `src/ui/scripts.rs` testen. Zunächst mit `cargo test ui::scripts` prüfen.
- [x] `show(ui: &mut egui::Ui, lang: Language, cards: &[Script], state: &mut ViewState, data: &mut Deck) -> Option<Action>` mit Eingabefeldern, Verlauf, Ausgabe und Editor implementieren.
- [x] Interaktionen und Layout mit egui ohne Display prüfen.

### 5. Einbindung und Abnahme

- [x] In `src/app/scripts.rs` und `src/app/updates.rs` Tests für bestätigte Werte, Doppelstarts, Einstellungen, Statusnavigation und Beenden schreiben und zunächst rot prüfen.
- [x] In `src/app.rs`, `src/app/merge_requests.rs`, `src/ui/mod.rs` und `src/i18n.rs` Ansicht, Status, Übersetzungen, Hintergrundereignisse und Dialoge einbinden. Kopfzeile bei 920 Pixeln prüfen.
- [x] In `README.md` die Einrichtung mit fiktiven Daten dokumentieren. Mit `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test --verbose` und Windows-GNU-Release prüfen und lokal sichern.
