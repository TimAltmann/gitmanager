# Lokale Skripte in GitManager

**Gewählt ist [Variante C – Skriptkarten](../../skripte.html).** Alle Karten
zeigen ihre Eingabefelder und den letzten Status gleichzeitig. Die HTML-Vorschau
simuliert die Abläufe mit erfundenen Daten. Die folgenden Regeln für die
Ausführung sind ein Vorschlag für die erste Version.

## Bedienung

Der Reiter „Skripte“ steht auch ohne ausgewähltes Repository zur Verfügung.
Bei der ersten Nutzung führt „Skript hinzufügen“ zum Editor. Danach erscheinen
die Karten in der Reihenfolge, in der sie angelegt wurden, bei genügend Breite
in zwei Spalten. Auf schmalen Fenstern wechseln sie in eine Spalte.

Eine Karte enthält Name, letzten Status, „Bearbeiten“, Eingabefelder,
„Standardwerte“ und die Startaktion. Ein Klick auf den letzten Status öffnet
Zeitpunkt, Dauer, verwendete Werte und Ausgabe. Während eines Laufs bleibt
GitManager bedienbar. Die Statusleiste führt von jeder Ansicht zurück zur Karte.

### Beispiel für zwei zusammengehörige Schritte

1. Zwei Karten verwenden dieselbe lokale PowerShell-Datei mit unterschiedlichen
   Sicherungen. Auf jeder Karte wählt man eine zugelassene Zieldatenbank.
   Vor dem Überschreiben zeigt die Bestätigung Quelle, Server, Ziel und
   den Hinweis auf getrennte Verbindungen und Datenverlust.
2. Nur nach Erfolg bietet die Karte „Weiter zu Rechte vergeben“ an.
   Der Klick übernimmt die tatsächlich verwendete Datenbank in die zweite
   Karte und hebt diese hervor. Der Benutzer lässt sich noch ändern.
   Die Rechtevergabe erfordert einen eigenen Start.
3. Ein unabhängiges Skript, etwa für einen Bericht, kann stattdessen
   Zeitraum und Ausgabeformat abfragen. Die Anwendung braucht keine
   eingebauten Datenbanknamen, SQL-Befehle oder Berechtigungsregeln.

## Lokale Einrichtung

- Die persönliche GitManager-Konfiguration enthält eine anfangs leere
  Kartenliste. Jede Karte hat eine stabile ID, Anzeigenamen, absoluten
  Pfad zu einer vertrauenswürdigen lokalen `.ps1`-Datei und geordnete Parameter.
  Es gibt keine automatische Suche nach Skripten in Repositories.
- Pro Parameter definiert der Editor Beschriftung, PowerShell-Parametername,
  Typ und Standardwert. Zur Wahl stehen Text, Auswahlliste und ein auf der
  Karte schreibgeschützter Festwert. Alle Werte sind für den Start erforderlich.
  Namen müssen je Karte eindeutig sein, Vorgaben in der Auswahlliste vorkommen.
- „Bearbeiten“ speichert geänderte Vorgaben. Die Eingaben auf einer Karte
  gelten für einen Lauf. Danach lädt die Karte ihre Vorgaben erneut.
  Andere Karten behalten ihre Eingaben. „Standardwerte“ setzt nur die
  jeweilige Karte zurück.
- Je Karte lassen sich eine Bestätigung mit Warntext und eine optionale
  Folgekarte mit einer Zuordnung von Quell- zu Zielparameter einrichten.
  Beim Übernehmen wird der Wert gegen die aktuelle Zieldefinition geprüft.
  Bei einem ungültigen Ziel bleibt die Folgekarte unverändert und die UI
  erklärt den Fehler. Wer die Konfiguration einer der beiden Karten oder
  ihre Verknüpfung bearbeitet und speichert, kann das alte Ergebnis weiterhin
  ansehen. Erst ein neuer erfolgreicher Lauf erlaubt die Übergabe wieder.
  Entfernen einer Karte erfordert Bestätigung und löst
  ihre Verknüpfungen. Die Skriptdatei bleibt erhalten.
- Keine Passwörter als Parameter oder Vorgaben. Anmeldedaten verwaltet
  das lokale Skript außerhalb von GitManager. Ausgaben und tatsächliche
  Laufwerte liegen ausschließlich im Arbeitsspeicher der Sitzung.

## Ausführung und Rückmeldung

Vorgeschlagen ist zunächst PowerShell mit `pwsh`, unter Windows alternativ
Windows PowerShell. Ein lokales Skript kapselt bei Bedarf den SQL-Aufruf.
Es ist auch dafür verantwortlich, nach einem Fehler den Datenbankzustand zu
prüfen, den Mehrbenutzerbetrieb soweit möglich wiederherzustellen und einen
Fehler zu melden. Ein angezeigter Fehler verspricht keine Rücknahme.

Ein Hintergrundauftrag prüft Datei und Laufzeitumgebung und startet die Datei
im Skriptverzeichnis ohne interaktive Eingabe. Namen und Werte werden als
einzelne Argumente übergeben. Keine zusammengesetzte Befehlszeile,
keine Änderung der Ausführungsrichtlinie und keine automatische Rechteerhöhung.
Die Bestätigung bezieht sich auf genau die Werte, die der Auftrag übernimmt.

Für den ersten Stand läuft pro GitManager-Instanz höchstens ein Skript.
Weitere Startaktionen und Änderungen an der laufenden Karte sind gesperrt.
Minimieren ins Tray bleibt möglich. Ein Update-Neustart wartet. Bei „Beenden“
über Fenster oder Tray bietet GitManager „Geöffnet lassen“ und „Nach dem Lauf
beenden“ an. Im zweiten Fall liest GitManager die Ausgabe weiter und beendet
sich erst nach Prozessende. Bei einem Fehler bleibt das Fenster mit der
Diagnose geöffnet. Ein laufender Restore wird dabei nicht abgebrochen.

Die Karte zeigt „Läuft“ mit Dauer. Nur bei einer expliziten Ausgabezeile
wie `PROGRESS 45` erscheint zusätzlich ein Prozentbalken. Der Prozess liest
beide Ausgabekanäle parallel, die UI hält nur einen begrenzten Auszug vor.
Exitcode 0 meldet Erfolg. Andere Exitcodes oder Startfehler zeigen eine
Diagnose. Der letzte Lauf bleibt bis zum nächsten Start dieser Karte sichtbar.
Ein fehlgeschlagener Lauf bietet keine Folgeaktion an.

## Ansätze und Prüfung

**A – Eigener Reiter mit Liste** bietet viel Platz für lange Ausgaben.
Man sieht die Eingaben erst nach Wahl eines Skripts. **B – Schnellstart**
spart einen Reiter und verdeckt einen Teil der Repo-Liste.
**C – Skriptkarten** wurde optisch bevorzugt. Für wenige häufige Aufgaben
entfällt die Vorauswahl. Bei vielen Karten muss man weiter scrollen.

Die Umsetzung kann die vorhandene Konfigurationsspeicherung und die
Hintergrundaufträge der Repo-Karten als Vorbild nutzen. Zu prüfen sind
leere und ältere Konfigurationen, deutsche und englische Beschriftungen,
die Kopfzeile bei 920 Pixeln, der Wechsel zur Repo-Liste während eines Laufs,
ungültige Werte, Doppelstarts, Fehler und die Übergabe eines vom Standard
abweichenden Ziels. Automatisierte Tests verwenden simulierte Prozesse und
erfundene Daten. Interne Dateipfade und echte Skripte bleiben außerhalb des Projekts.
