# Programme aus der Repo-Karte starten

Oben rechts neben der Solution-Auswahl stehen die Build- und Startaktionen.
Neben dem Git-Status steht „Läuft“ in Blau, solange das Programm der ausgewählten
Solution ausgeführt wird. Ein geöffnetes IDE-Fenster allein zählt nicht.

## Verhalten

- Start öffnet eine vorhandene EXE ohne Build. Fehlt die Datei, bleibt Start
  ausgegraut und gesperrt. Vor dem Ausführen wird der Dateipfad erneut geprüft.
- Build und Rebuild starten das Programm nach erfolgreichem Bauen der ausgewählten
  Solution, des Filters oder des Projekts. Bei Fehlern bleibt die Anwendung
  geschlossen und die Karte bietet eine Diagnose an.
- Bei mehreren ausführbaren Zielen wählt der Benutzer das Programm. Die
  Zuordnung gehört zur Solution im jeweiligen Arbeitsverzeichnis.
- Die Oberfläche bleibt bedienbar. Die Statuszeile nennt die laufende EXE im
  Tooltip. Die Prüfung läuft außerhalb der UI und nur bei sichtbarer Liste.

## Ansätze

Ein Verzeichnisscan nach der neuesten EXE könnte alte Programme oder Hilfsprogramme
erwischen. Deshalb liefert der Build seine ausführbaren Ziele selbst. Für den
Status ergänzen Prozesspfade die von GitManager gestarteten Prozesse. Damit
lassen sich auch externe Starts aus üblichen Ausgabeordnern erkennen.
Ein Vergleich nur über Dateinamen würde gleichnamige Worktrees verwechseln.
