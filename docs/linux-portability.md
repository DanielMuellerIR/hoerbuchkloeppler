# Hörbuchklöppler für Linux x86_64

## Desktop-App und CLI mit Rust

Seit Version 1.4.48 nutzen Linux und Windows dieselbe Desktop-App und CLI
aus dem Rust-Workspace unter `windows/`. Die App spielt Kapitel ab und lässt
sie teilen, zusammenführen und umsortieren. App und CLI lesen `.hkproject`-Dateien
der Version 1 und erzeugen M4B-Hörbücher mit Kapiteln, Cover und Metadaten.
Für die AAC-Kodierung verwenden sie FFmpeg im Standard- oder Parallelmodus.

Die Desktop-Oberfläche bindet die variable Schrift Geist ein. Die
[SIL Open Font License 1.1](../windows/ui/fonts/Geist-OFL.txt) liegt bei
den eingebetteten Frontend-Dateien.

Die Werkzeugleiste enthält auch die Fenstersteuerung. Das Fenster lässt
sich am App-Namen oder an der freien Fläche in der Leiste ziehen und per
Doppelklick maximieren oder wiederherstellen. Größenänderung am Rand und
Andocken beim Ziehen laufen über GTK und die jeweilige Fensterverwaltung.

Für einen lokalen Build unter Linux x86_64 werden Rust, die
Entwicklungspakete für GTK 3 und WebKitGTK 4.1 sowie die Tauri-Abhängigkeiten
benötigt. Im Verzeichnis `windows/` ausführen:

```bash
cargo build --release --locked -p hbk-desktop -p hbk-cli
```

Die Programme `Hoerbuchkloeppler` und `kloeppler` erwarten im benachbarten
Ordner `tools/` ausführbare Programme oder Links für `ffmpeg`, `ffprobe` und
`mediainfo`. Für die Wiedergabe wird `/usr/bin/paplay` aus `pulseaudio-utils`
benötigt. Sind die drei Medienwerkzeuge im Suchpfad installiert, lassen sie
sich nach dem ersten Build im Standard-Ausgabeordner so verknüpfen und prüfen.

```bash
mkdir -p target/release/tools
for tool in ffmpeg ffprobe mediainfo; do
  ln -s "$(command -v "$tool")" "target/release/tools/$tool"
done
target/release/Hoerbuchkloeppler --hbk-install-health
target/release/kloeppler --help
```

Der Export setzt ein lokales Dateisystem mit Verzeichnissperren und
`renameat2` für den exklusiven bzw. atomaren Dateitausch voraus. Ein Linux-
Installer und automatische Updates für Linux sind nicht enthalten.

Ein aktives PulseAudio- oder PipeWire-Gerät lässt sich mit einer stummen
Hörprobe prüfen. Der Test erzeugt eine WAV-Datei, verfolgt die Wiedergabe
bis zum Ende und bricht einen zweiten Durchlauf vorzeitig ab. Der angegebene
Ordner muss `ffmpeg` enthalten.

```bash
HBK_TEST_TOOLS=/usr/bin cargo test --locked -p hbk-playback \
  pulse_reports_position_and_stops -- --ignored
```

## Historische Swift-Probe vom 2026-10-07

Die folgenden Ergebnisse beziehen sich auf den damaligen Versuch, den
macOS-Code unter Linux zu bauen. Die Linux-Version verwendet Rust.

Der geprüfte Swift-Stand unterstützt macOS.
Ein unveränderter Core-Build unter Linux scheitert bereits an
`AudioFile+Extensions.swift: import AVFoundation`. Das Austauschen der
gebündelten Werkzeuge reicht für einen Linux-Port nicht aus.

Geprüfter Quellstand: `bccce6c1251737e0a2bf2ab6de81139aa8fface0` (1.4.22).
Gegenprobe unter Linux x86_64 mit Swift 6.0.3, Ubuntu-24.04-Container auf einem
Linux-Mint-22.2-Host, begrenzt auf zwei CPUs und zwei GiB RAM. Die Quellen waren
im Container nur lesbar eingebunden; Build- und Audiodaten blieben im
Wegwerf-Container. Auf dem Host wurden keine Werkzeuge installiert.

### Ausgeführte Gegenproben

- `swift build -j 2 -Xswiftc -warnings-as-errors` für das vollständige Package:
  Exit 1 wegen fehlendem `AVFoundation`. `swift-argument-parser` 1.7.1 wurde
  aufgelöst; der Befund ist kein bloß fehlender Paketdownload.
- Die unveränderten Dateien `AudioSettings.swift`, `SettingsManager.swift` und
  `LoudnessMeasurement.swift` bauen separat mit Swift-Sprachmodus 6 und
  Warnungen als Fehler. Geprüft wurden Bitratengrenzen, tolerante Dekodierung,
  Normalisierung, Workergrenze, Einstellungs-Roundtrip und Pegelberechnung.
- Linux-ffmpeg 6.1.1 erzeugt eine zweisekündige AAC-M4B mit zwei Kapiteln.
  ffprobe bestätigt Codec, Mono, 32 kHz, Dauer sowie Titel und Grenzen beider
  Kapitel. Vollständige Dekodierung mit Fehlerabbruch besteht.

Reproduktion der beiden positiven Teilproben auf Linux mit vorhandenen
Werkzeugen `swiftc`, `ffmpeg` und `ffprobe`:

```bash
bash tests/experiments/linux_core_probe.sh
```

Das Skript übersetzt die drei wirklichen Core-Dateien, keine Kopien ihrer
Implementierung. Sein kleiner Harness und alle erzeugten Daten liegen in einem
eigenen temporären Ordner, der beim Ende entfernt wird. Die Audio-Probe nutzt
den nativen Linux-AAC-Encoder `aac`. Sie prüft den Werkzeugweg, keine akustische
Gleichwertigkeit zum macOS-Encoder `aac_at/cvbr` und keine fertige CLI-Portierung.

### Plattformgrenzen des geprüften Swift-Stands

| Bereich | Aktuelle Bindung | Erforderliche Trennung |
| --- | --- | --- |
| Medienanalyse | `AudioImportService`, `AudioFile+Extensions`, AVFoundation/CoreMedia | Dauer, Audio-Streams, Tags, Sprache, Kapitel und Artwork über einen gemeinsamen Analysevertrag liefern; Linux-Backend gesondert prüfen |
| Daten und Frontend | `AudioFile`/`FoundFile` und weitere Modelle in `ConversionSession`; `Combine`, AppKit, Main-Actor-Zustand | Transport- und Planungsmodelle vom beobachtbaren App-Zustand trennen; die CLI benötigt dieselben geprüften Daten ohne AppKit |
| CLI-Coverausgabe | `KloepplerCLI` importiert AppKit und erzeugt ASCII aus `NSImage` | Bildausgabe hinter einen Plattformadapter legen; JSON und Konvertierung davon unabhängig halten |
| Bilder | ImageIO, AppKit-Coverbilder | Größen-/Decode-Grenzen, gespeicherte Coverbytes und Vorschau getrennt behandeln |
| Projekt-Fingerprints | CryptoKit in `AudiobookProject` | SHA-256-Implementierung mit plattformneutralem Vertrag und identischem Projektformat wählen |
| Dateien und Ausgabe | Darwin, `renameatx_np`, `fcntl`, xattrs, unterschiedliche `stat`-Felder | Linux-Implementierung des bestehenden Besitz-, Sperr-, Austausch- und Rollbackvertrags; ein bloßer Importwechsel zu Glibc genügt nicht |
| Prozesse und Terminal | Darwin-Signale/Polling, Annahmen über Prozessgruppen und Locale-Funktionen | Prozessgruppen samt Nachkommen, begrenztes Pipe-Lesen, Signal-Exit-Codes und Terminalbreiten auf Linux tatsächlich prüfen |
| Werkzeuge und Encoder | macOS-Mach-O-Ressourcen, `aac_at`, vorhandene MediaInfo-Auswertung | Linux-Werkzeuge und Encoder ausdrücklich auflösen; keine macOS-Binaries laden; Abweichungen als Plattformverhalten dokumentieren |

Der bestehende Ausgabeschutz ist eine wesentliche Grenze: Bereits geplante
Quellen und Zielverzeichnisse werden erneut auf Identität geprüft; temporäre
Dateien bleiben an Deskriptoren und Besitzer gebunden; Austausch und Rückzug
dürfen fremde Einträge nicht löschen. Diese Eigenschaften müssen unter Linux
erhalten und gegen dortige Dateisystem-Rennen geprüft werden.

Diese Tabelle beschreibt den Swift-Stand der Probe vom 2026-10-07.
Der oben beschriebene Linux-Build verwendet den gemeinsamen Rust-Workspace
mit Tauri.
