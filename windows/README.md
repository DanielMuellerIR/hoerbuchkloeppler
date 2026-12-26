# Hörbuchklöppler für Windows 11 x64

Die Windows-App und `kloeppler.exe` lesen MP3, M4A, M4B, MP4, WAV und FLAC.
Sie erstellen M4B-Dateien mit Kapiteln, Metadaten und optionalem Cover.
Die Desktop-App benötigt die WebView2-Laufzeit und für die Wiedergabe ein
Windows-Standardausgabegerät. FFmpeg, FFprobe und MediaInfo liegen im Paket.

![Hörbuchklöppler mit zehn Kapiteln unter Windows 11](../docs/screenshots/windows-de.png)

## Installation und erste Schritte

1. Den persönlichen Installer `Hoerbuchkloeppler-<Version>-x64-Setup.exe`
   starten. Er installiert für das aktuelle Konto unter
   `%LOCALAPPDATA%\Programs\Hoerbuchkloeppler`. Die CLI lässt sich optional
   in den Benutzer-PATH aufnehmen. Danach ein neues Terminal öffnen.
2. Im Startmenü Hörbuchklöppler öffnen. Über „Hinzufügen“
   Quellen auswählen oder aus dem Explorer ins Fenster ziehen. Ordner werden
   natürlich sortiert. Ein Bild lässt sich auf das Coverfeld ziehen.
3. Kapitel an der Note ziehen, mit Strg oder Umschalt auswählen und über
   „Nummerieren“ beschriften. Das Menü rechts neben „Zusammenführen“ enthält
   das Titelpräfix und die Befehle zum Verschieben und Löschen. Zum Teilen die Wiedergabe starten und „Teilen“
   drücken. Zusammenführen setzt unmittelbar angrenzende Abschnitte derselben
   Quelle voraus. Strg+Z und Strg+Y bearbeiten den Kapitelverlauf. In einem
   Textfeld gelten sie für den Text.
4. Mit Strg+S ein Projekt sichern. Strg+Umschalt+S speichert eine Kopie.
   Strg+N öffnet ein unabhängiges Fenster. Strg+Umschalt+O öffnet ein Projekt.
5. Mit „Hörbuch erzeugen“ oder Strg+R ein Ziel auf **lokalem NTFS** wählen.
   Die Vorschau zeigt alle Teile, Platzbedarf und bereits vorhandene Ziele.
   Bereits fertiggestellte Teile bleiben bei einem späteren Abbruch erhalten.
   Das Ergebnis lässt sich im Explorer anzeigen. Das Schließen des Protokolls
   lässt das Buch geöffnet.

Die freie Fläche in der Titelleiste verschiebt das Fenster. Unter den Buchdaten
öffnet „System bereit“ die Versionsdetails von FFmpeg und MediaInfo. Fehlt ein
Werkzeug, steht an dieser Stelle eine Fehlermeldung.

Die ZIP-Fassung läuft nach vollständigem Entpacken über
`Hoerbuchkloeppler.exe`. Die Starter, die Registrierung „Öffnen mit“ und die
integrierte Installation von Updates gehören zum Setup. Der Installer ändert
keine Standardanwendung für Audiodateien. Zum Entfernen der Installation
„Installierte Apps“ in Windows verwenden. Projekte und Einstellungen bleiben
erhalten. Benutzeroptionen liegen unter
`%LOCALAPPDATA%\io.github.danielmuellerir.hoerbuchkloeppler\settings.json`.

## CLI

Ohne PATH-Eintrag den vollständigen Pfad zum Starter verwenden. Die Option
`--help` listet alle Argumente auf. Im Fenster kopiert „CLI“ bei einem
unveränderten Ordnerimport einen PowerShell-Befehl und öffnet einen leeren
Tab in Windows Terminal. Den Befehl vor dem Einfügen prüfen.

```powershell
kloeppler.exe --help
kloeppler.exe 'D:\Quellen\Lesung' --inspect --format json
kloeppler.exe --file 'D:\Ton\01.wav' --file 'D:\Ton\02.flac' --title 'Lesung' --output 'D:\Bücher\Lesung.m4b'
kloeppler.exe --project 'D:\Lesung\Buch.hkproject' --mode standard --format json --output 'D:\Bücher\Neu.m4b'
```

`--inspect` erzeugt keine Ausgabedatei. Das Inspektionsformat hat Version 1.
Konvertierungen mit `--format json` schreiben je Ereignis eine UTF-8-JSON-Zeile
mit Schema 2 nach stdout, Diagnosen gehen nach stderr. Exitcodes sind 0 für
Erfolg, 1 für Verarbeitungsfehler, 64 für Syntaxfehler und 130 für einen
angenommenen Konsolenabbruch. Die CLI sucht nie nach Updates.

## Wechsel zwischen Mac und Windows

Eine `.hkproject`-Datei enthält Bearbeitungen, Einstellungen und gegebenenfalls
Coverdaten. Die Audiodateien müssen mitreisen. Das Projekt **oberhalb der
Quellen** speichern und den gesamten Ordner kopieren. Relative Pfade verwenden
Schrägstriche. Absolute Windows-Pfade werden in Version 1 als `/C:/…` oder
`//Server/Freigabe/…` dargestellt. Ein fremder absoluter Pfad gilt als nicht
verfügbar. Bei fehlendem relativen Namen prüft Windows die kanonisch
gleichwertigen Unicode-Schreibweisen. Die vollständigen SHA-256-Prüfsummen
bleiben verbindlich. Geänderte oder fehlende Quellen blockieren die Ausgabe.
Die Größenlimits sind 48 MiB für das Projekt und 32 MiB für das Cover.

Die Windows-Fassung verwendet den nativen AAC-LC-Encoder von FFmpeg mit
Zielbitrate. Apple-CVBR bleibt macOS vorbehalten. Die Voreinstellung für Sprache
beträgt 48 kbit/s, 32 kHz, Mono. Beim vollständigen, unveränderten Durchlauf
einer Quelle kann die Direktkodierung greifen. Nach Schnitten oder Umordnungen
verwendet der Standardmodus temporäre WAV-Dateien. Der Parallelmodus verteilt
AAC-Blöcke mit überlappendem Kontext auf mehrere Prozesse. Die Platzvorschau
rechnet vorsichtshalber mit dem regulären Export. Lange Titel und mehr als
255 Kapitel nutzen die QuickTime-Kapitelspur ohne den begrenzten Nero-Index.

## Schutz der Ausgabe

Die Anwendung reserviert den Zielnamen und prüft das Ziel sowie die
Elternverzeichnisse anhand von Windows-Datei-IDs. Bei einem Ersatz wird das
bisherige Ziel kurzzeitig unter einem Sicherungsnamen gehalten. Das neue Ziel
wird ohne Überschreibrecht umbenannt. Zwischen den beiden Schritten kann der
Zielname kurz fehlen. Die bisherige individuelle Zugriffssteuerung der Datei
wird dabei nicht übernommen. Die Verarbeitungsprozesse laufen in eigenen
Windows-Jobobjekten.

Bei einem Abbruch nach Beginn des Austauschs prüft der nächste Export an
dasselbe Ziel den Wiederherstellungsnachweis und die betroffenen Datei-IDs.
Bei einem unklaren Zustand die gemeldeten Dateien samt Sicherung aufbewahren.
Nach einem Prozessabsturz vor dem Austausch können private Arbeitsordner
zurückbleiben. Ein neuer Versuch verwendet einen anderen Ordner.
Netzlaufwerke, exFAT, umgeleitete Ausgabeordner und Cloud-Platzhalter sind
keine unterstützten Ausgabeziele.

## Bauen und prüfen

Für den regulären Windows-Build werden eine x64-PowerShell, Rust mit dem
Ziel `x86_64-pc-windows-msvc`, Visual Studio C++ Build Tools, Windows SDK und
Python ab 3.11 benötigt. Für das Setup kommt NSIS 3 hinzu. Die statische
Oberfläche benötigt keinen Node-Build. Aus dem Repository heraus ausführen.

```powershell
.\build.ps1
.\build.ps1 -Installer -MakeNsis 'C:\Program Files (x86)\NSIS\makensis.exe'
.\build.ps1 -CliOnly -Offline
```

Der erste Build lädt die Cargo-Abhängigkeiten gemäß `Cargo.lock` und die
[festgelegten Werkzeugarchive](tools/prepare-tools.py) mit Längen- und
SHA-256-Prüfung. `-Offline` setzt bereits vorhandene Caches voraus. Der
Ausgabeordner enthält die Programme, Werkzeuge, Herkunftsnachweise und
Lizenzen. Für jeden Lauf einen neuen Ausgabeordner verwenden. Vor dem
Paketbau startet das Skript die Laufzeitprüfung von GUI und CLI und
vergleicht ihre Versionsmeldungen mit `VERSION`. Bei einem Versionswechsel
auch die Paketversionen in `crates/cli/Cargo.toml`, `desktop/Cargo.toml`,
`desktop/tauri.conf.json` und die Lockdatei aktualisieren.

GUI und CLI teilen sich [Projektmodell](crates/book/src/project.rs),
[Import](crates/import/src/lib.rs), [Medienverarbeitung](crates/media/src/lib.rs)
und [Dateischutz](crates/platform/src/destination.rs). Der [Tauri-Host](desktop/src/main.rs)
verwaltet je Fenster eine Sitzung und bietet der [Oberfläche](ui/protocol.md)
die Bearbeitungsaktionen an. Änderungen am Swift- oder Rust-Kern mit den
[plattformübergreifenden Audioproben](../tests/parity/README.md) und den
[Windows-Tests](../tests/windows/README.md) abgleichen.

## Private Updates

Unter Einstellungen kann die tägliche Suche aktiviert werden. Über „···“
ist jederzeit eine manuelle Suche möglich. Ein Angebot zeigt Version,
Änderungen und Downloadgröße. Man kann es verschieben, überspringen oder
installieren. Vor der Installation alle Fenster speichern und laufende
Vorgänge beenden. Ohne eingebettete Feed-Adresse und öffentlichen Schlüssel
bleibt der Kanal deaktiviert. Für die verwendete Fassung gibt es keinen
öffentlichen Updatefeed. Die [Paketdokumentation](packaging/README.md)
beschreibt die Signaturprüfung, den Versionswechsel und den Rückfall.
Die Minisign-Prüfung des Updatepakets und eine Authenticode-Signatur des
Installers sind zwei getrennte Verfahren.

Ein Build ohne Kanal kann sich die erste Fassung mit Updatekanal nicht
selbst herunterladen. Für diesen Wechsel die App schließen, die vorhandene
Installation über „Installierte Apps“ entfernen und das neue Setup
ausführen. Das Setup überschreibt keine vorhandenen Installationsordner.
