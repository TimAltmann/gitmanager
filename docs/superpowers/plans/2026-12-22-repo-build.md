# Repo Builds Implementation Plan

**Ziel** Auf der Repository-Karte die gewählte Solution bauen, starten und die laufende Anwendung erkennen.

**Architektur** Rust-Worker führen MSBuild aus und prüfen laufende Anwendungen. egui erhält Ergebnisse pro Arbeitsverzeichnis und Solution.

**Technik** Rust, egui, MSBuild, .NET SDK und Windows-Prozess-APIs.

**Entwurf** [Programme aus der Repo-Karte starten](../specs/2026-12-22-repo-build-design.md)

## Randbedingungen

Kein Dateizugriff beim Zeichnen, keine Shell-Interpolation. Deutsche und englische Beschriftung.

## Prüfbereiche und Umsetzung

- [x] In `src/project/build.rs` zuerst Buildfehler und gefilterte Projekte testen, dann den direkten Aufruf und die Ausgabeerfassung ergänzen. Mit einer Windows-Testsolution gegenprüfen.
- [x] In `src/project/running.rs` gleiche EXE-Namen in zwei Worktrees und Filter testen, dann Prozesspfade der ausgewählten Datei zuordnen.
- [x] In `src/app/project.rs` Doppelstarts, fehlende Ziele und Auswahlspeicherung testen, dann Hintergrundjobs und Auswahl verbinden.
- [x] In `src/ui/repo_list.rs` und `src/ui/repo_card_chips.rs` Aktionsziele und Platzierung auf breiten und schmalen Karten prüfen.
- [x] `cargo fmt --check`, Clippy, vollständige Tests und Windows-Release-Build ausführen.
