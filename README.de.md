**🌐 Sprache / Language:** [English](README.md) · [Deutsch](README.de.md)

# Hörbuchklöppler

Hörbuchklöppler baut aus Audiodateien ein `.m4b`-Hörbuch mit Kapiteln, Cover
und Metadaten.

![Hauptfenster mit Cover, Metadaten und den zehn Kapiteln von „Das letzte Licht“](docs/screenshots/main-de.png)

Die macOS-App und das Kommandozeilenprogramm `kloeppler` lesen MP3, M4A,
M4B, MP4, WAV und FLAC. Beide übernehmen eingebettete Kapitel aus M4A,
M4B und MP4. Der MP4-Index steht am Anfang der Ausgabedatei, damit Player
schon während des Ladens auf die Kapitel zugreifen können.

App und CLI verwenden Deutsch, wenn Deutsch in macOS an erster Stelle der
bevorzugten Sprachen steht. Sonst verwenden sie Englisch. Nach einer Änderung
startest du die App neu. Die CLI-Option `--language` legt die Audiosprache
des Hörbuchs fest.

Für [Windows 11 x64](windows/README.md) gibt es eine Desktop-App und eine
CLI mit gemeinsamem Rust-Kern. Beide lesen Projekte der Version 1. Hörbücher
werden auf lokalem NTFS gespeichert. Für AAC verwendet Windows den Encoder
von FFmpeg mit der gewählten Zielbitrate. Private Updates benötigen einen
eingerichteten Kanal.

Der [experimentelle Build für Linux x86_64](docs/linux-portability.md) nutzt
denselben Rust-Kern und dieselbe Desktop-Oberfläche. Er braucht lokal
installierte Programme für FFmpeg, FFprobe und MediaInfo.

![Die Windows-App mit demselben Projekt und der Werkzeugleiste in der Titelleiste](docs/screenshots/windows-de.png)

Die Anwendung verarbeitet Audio, Cover und Projekte lokal. Unter Windows
ruft sie bei der Updatesuche den eingerichteten Kanal ab. Die
[Windows-Anleitung](windows/README.md#private-updates) erklärt die optionale
Hintergrundsuche und die Installation.

## Audioqualität und Dateigröße

Die Voreinstellung für Sprache ist Mono-AAC mit 48 kbit/s und 32 kHz.
Die 49 Sekunden lange Vergleichsaufnahme belegt damit 299 KB und mit
128 kbit/s 772 KB. Mit der Voreinstellung ist die Datei rund 61 % kleiner.
Die Aufnahme *Wunder über Wunder* stammt aus LibriVox'
[Sammlung deutscher Gedichte 018](https://archive.org/details/sammlung_deutscher_gedichte_018_1506_librivox).

Für Musik oder Hörspiele kannst du Bitrate und Abtastrate erhöhen und
Stereo wählen.

<p align="center">
  <img src="docs/screenshots/settings-de.png" width="900" alt="Audioeinstellungen mit Mono, 48 kbit/s und 32 kHz">
</p>

## Kapitel bearbeiten und Projekt speichern

Importiere einen Ordner oder zieh Audiodateien ins App-Fenster. Aus jeder
Datei ohne Kapitelmarken entsteht ein Kapitel. Du kannst Titel ändern,
Kapitel verschieben und eine Auswahl mit gemeinsamem Präfix nummerieren.

Zum Teilen spielst du das Kapitel in der Liste ab und klickst an der
gewünschten Stelle auf **Teilen**. **Zusammenführen** verbindet das
ausgewählte Kapitel mit dem folgenden, wenn die Abschnitte in derselben
Quelle direkt aneinandergrenzen. Cmd+S speichert die Arbeit als
`.hkproject`. Das Projekt verweist auf die Audiodateien und speichert
Kapiteländerungen, Metadaten, Cover und Konvertierungseinstellungen.
Du kannst es erneut öffnen oder an die CLI übergeben.
[Projekte und Kapitelbearbeitung](docs/projects.md)

Die App liest Cover und Tags aus den Quellen. Du kannst ein eigenes Cover
auswählen und die Buchmetadaten bearbeiten. Die Ausgabevorschau zeigt die
geplanten Dateien vor der Kodierung. In den Audioeinstellungen kannst du
die Lautheit analysieren und das ganze Buch mit einem gemeinsamen Pegel
auf −18 LUFS angleichen, soweit die Spitzengrenze es zulässt. Eine
Maximaldauer teilt lange Bücher in Dateien mit den Endungen `-01`,
`-02` und so weiter auf.
[Kodierung und Lautheit](docs/encoding.md)

## Installieren oder bauen

App und CLI für Mac sind auf macOS 13 oder neuer für Apple Silicon und Intel
ausgelegt. Für den App-Build brauchst du Xcode mit Swift 6. Für die CLI
genügen die Xcode-Kommandozeilenwerkzeuge mit Swift 6. Beim ersten Build
lädt `build.sh` festgelegte Fassungen von `ffmpeg` und `mediainfo`. Das
App-Bundle enthält GPL-lizenziertes `ffmpeg`.
[Abhängigkeiten und Lizenzen](docs/dependencies.md)

```bash
git clone https://github.com/DanielMuellerIR/hoerbuchkloeppler.git
cd hoerbuchkloeppler
./build.sh              # Ad-hoc-signierte App im Projektordner und CLI
./build.sh --cli-only   # nur das Kommandozeilenprogramm bauen
./build.sh --help
```

### Notarisierten Build installieren

`install.sh` benötigt ein Developer-ID-Application-Zertifikat und ein
`notarytool`-Profil im Schlüsselbund. Den Profilnamen legst du mit
`NOTARY_PROFILE` oder der lokalen Git-Einstellung
`hoerbuchkloeppler.notaryProfile` fest. Für Ad-hoc-Signierung genügt
`build.sh`.

```bash
./install.sh                 # bauen, notarisieren, Ticket anheften, prüfen und nach /Applications installieren
./install.sh --no-notarize   # Developer-ID-signierter Test-Build im Projekt
./install.sh --no-install    # notarisierte App im Projekt
./install.sh --help
```

### DMG für einen weiteren eigenen Mac bauen

`release.sh` verwendet dasselbe Zertifikat und Profil. Es legt die
notarisierte App in ein separat notarisiertes DMG für die eigenen Macs.

```bash
./release.sh                     # dist/Hörbuchklöppler-<version>-<arch>.dmg
./release.sh --no-finder-layout  # Finder-Fensterlayout überspringen
```

## Kommandozeile unter macOS

Diese Befehle machen die lokal gebaute CLI vom Projektordner aus in der
Shell verfügbar.

```bash
export PATH="$PWD/HoerbuchkloepplerCore/.build/release:$PATH"
kloeppler --help
```

Wähle genau eine Eingabeform, einen Ordner, ein gespeichertes Projekt oder
eine geordnete Liste von Audiodateien.

```bash
kloeppler "/pfad/zu/kapiteln" --title "Mein Buch" --output "Mein Buch.m4b"
kloeppler --file "Mein Buch.m4a" --inspect --max-duration 24
kloeppler --project "Mein Buch.hkproject" --inspect --format json
kloeppler --file 02.wav --file 01.wav --normalize-loudness --output "Mein Buch.m4b"
```

- Öffne ein Projekt mit `--project` oder gib mit wiederholtem `--file` die
  gewünschte Reihenfolge an. `--inspect` analysiert die Quellen und zeigt
  die geplanten Ziele, ohne Dateien anzulegen. `--format json` liefert den
  Analysebericht als JSON und Konvertierungsereignisse als JSON Lines.
- Wähle Audioeinstellungen mit `--mode`, `--bitrate`, `--samplerate`,
  `--mono` oder `--stereo`. `--workers` begrenzt die Kodierprozesse,
  `--import-workers` die gleichzeitigen Quellanalysen.
- `--analyze-loudness` misst die Buchlautheit. `--normalize-loudness`
  misst sie und passt den Pegel für das gesamte Buch an.
- Überschreibe Tags mit `--title`, `--author`, `--genre`, `--narrator`,
  `--series`, `--volume-number` und `--language`. `--cover` wählt ein
  Cover, `--no-cover` lässt es weg.
- `--max-duration` teilt nach Dauer, `--output` setzt einen Zielordner
  oder einen vollständigen `.m4b`-Pfad. Die Ausgabe landet standardmäßig
  im Elternordner der Quelle. `--verbose` gibt mehr Diagnosedetails aus.
  `--force` erlaubt in Skripten das Überschreiben vorhandener Ausgaben.

Der Exit-Code ist `0` bei Erfolg, `64` bei ungültigen Argumenten, `130`
nach einem angenommenen Abbruch mit Ctrl-C und `143` nach einem
angenommenen SIGTERM.
[CLI-Referenz und Prüfungen](docs/build-and-test.md#cli-kloeppler)

## Kodiermodi unter macOS

Wenn du eine Datei mit einer Tonspur vollständig und in ursprünglicher
Reihenfolge in eine M4B-Datei umwandelst, kodieren App und CLI den Ton in
einem Durchgang. Du kannst dabei Kapitel umbenennen, teilen oder zusammenführen.
So entfallen temporäre Audiodateien und zusätzliche Pausen an Kapitelgrenzen.
Wenn du Ton entfernst, Kapitel umsortierst, mehrere Quellen kombinierst oder
die Ausgabe aufteilst, gilt der gewählte Modus.

- **Performance (Voreinstellung)** kodiert die Kapitel parallel und
  verbindet die AAC-Segmente ohne erneute Kodierung. Das braucht weniger
  temporären Speicher. Die vom Encoder hinzugefügten Samples an den
  Segmenträndern können die Übergänge gegenüber den Kapitelmarken verschieben.
- **Standard** bereitet WAV-Dateien vor und kodiert das Buch in einem
  durchgehenden AAC-Lauf. Das eignet sich für Musik, die über Kapitelgrenzen
  hinweg läuft. Bei langen Büchern können mehrere GB an WAV-Dateien anfallen.

Beide Modi nutzen Apples AAC-Encoder AudioToolbox mit begrenzter variabler
Bitrate. Die optionale Lautheitsanalyse braucht nur bei der Verarbeitung
in Abschnitten temporäre WAV-Dateien.

![Konvertierungsprotokoll mit dem Fortschritt für jedes Kapitel und das gesamte Hörbuch beim parallelen Kodieren](docs/screenshots/conversion-de.png)

Bei Verdacht auf einen 32-Bit-Überlauf der AAC-Dauer stoppt der Import,
damit kein gekürztes Hörbuch entsteht. Bei der Ausgabe warnen App und CLI,
wenn ältere Player die Dauer einer Datei falsch lesen könnten. Die Grenze
liegt bei rund 37,28 Stunden bei 32 kHz und 27,05 Stunden bei 44,1 kHz.
Mit `--max-duration 24` teilst du das Buch an Kapitelgrenzen in Teile von
bis zu 24 Stunden. Ist ein Kapitel länger, teile es zuerst in der App.
[Details zur Kodierung](docs/encoding.md)

## Entwicklung und Lizenzen

[Architektur](docs/architecture.md) · [Bauen und testen](docs/build-and-test.md) · [Abhängigkeiten](docs/dependencies.md)

Der Projektcode steht unter der [MIT-Lizenz](LICENSE). Für die macOS-CLI
lädt SwiftPM Swift Argument Parser. Der macOS-Build verwendet die oben
beschriebenen FFmpeg-Programme unter GPL-3.0. Das Windows-Paket verwendet
einen separaten FFmpeg-Build unter LGPL-3.0. Für MediaInfo CLI gilt
BSD-2-Clause.
[Drittlizenzen](THIRD-PARTY-NOTICES.md)

[Änderungen](CHANGELOG.md)
