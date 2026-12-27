# Abhängigkeiten & eingebettete Binaries

## Swift-Pakete

- `swift-argument-parser` (≥ 1.3.0) — CLI-Parsing (`Package.swift`).

## Externe Werkzeuge unter macOS

| Tool | Wofür | Ort | Größe |
|---|---|---|---|
| `ffmpeg` | Audio-Slicing/Encoding/Muxing | `HoerbuchkloepplerCore/Sources/HoerbuchkloepplerCore/Resources/bin/ffmpeg` | ~67–76 MB |
| `mediainfo` | Metadaten-/Bitraten-Auslesen | `…/Resources/bin/mediainfo` | ~14M |

- Statische macOS-Binaries. **Nicht im Repo getrackt** — sie werden vom
  Build-Skript vom jeweiligen Anbieter in `Resources/bin/` geladen. Grund: `ffmpeg`
  ist GPL und die Binaries würden das Repo aufblähen.
- `build.sh` wählt FFmpeg passend zur Build-Architektur und baut auch die
  Release-App gezielt für diese Architektur (`ARCHS="$FFMPEG_ARCH"
  ONLY_ACTIVE_ARCH=YES`); `release.sh` kennzeichnet das DMG entsprechend als
  `Hörbuchklöppler-<version>-<arch>.dmg`. Apple-Silicon-Builds enthalten
  [FFmpeg 9.1 von Martin Riedl](https://ffmpeg.martin-riedl.de/) für `arm64`,
  Intel-Builds [FFmpeg 8.1.2 von evermeet](https://evermeet.cx/ffmpeg/) für
  `x86_64`. Beide bieten `aac_at` mit CVBR. MediaInfo 26.05 ist universal.
- Vor dem Einbau prüft `build.sh` die SHA-256-Prüfsummen von Archiv und
  entpacktem Programm sowie die Architektur von FFmpeg. Bei einem Upgrade
  Version, URL und beide Prüfsummen gemeinsam aktualisieren und einen realen
  Konvertierungslauf prüfen.
- Beim Build bindet das Package sie via `resources: [.copy("Resources/bin")]`
  (`Package.swift`) → sie landen im `Bundle.module`.
- Laufzeit-Auflösung: `FFmpegWrapper.getBinaryURL` sucht erst im `Bundle.module`,
  dann im `$PATH`, dann in den üblichen Installationsorten Homebrew
  (`/opt/homebrew/bin`, `/usr/local/bin`) und MacPorts (`/opt/local/bin`)
  (Fallback, falls die eingebetteten Binaries fehlen).
- `ffprobe` wird **nicht** benötigt — die Kapitelanalyse von M4A, M4B und MP4 läuft über
  `ffmpeg` (`-f ffmetadata`, ausgewertet mit `FFMetadata.decodeChapters`).
  So funktioniert der m4b-Re-Import
  auch ohne separat installiertes ffprobe.

## Externe Werkzeuge unter Windows und Linux

Der Windows-Build lädt und prüft FFmpeg, FFprobe und MediaInfo aus den
[festgelegten Archiven](../windows/tools/prepare-tools.py). Das Paket enthält
die Werkzeuge samt zugehörigen DLLs, Herkunftsnachweis und Lizenzhinweisen.
Für den experimentellen Linux-Build stammen die Werkzeuge aus der lokalen
Installation.
[Hinweise zum Linux-Build](linux-portability.md) ·
[Drittanbieterhinweise](../THIRD-PARTY-NOTICES.md#windows-paket)

## Ausführungsrecht (x-Bit)

Kann ein Datei-Sync (z. B. Cloud-Ordner) das x-Bit der Binaries im Working-Tree
strippen, failt `Process()` mit `Permission denied`. Fix siehe
[operations.md](operations.md) → „Ausführungsrecht der Binaries".
