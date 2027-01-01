# Windows 11 prüfen

Die Tests aus der Wurzel des Repositorys mit einem neuen lokalen
NTFS-Arbeitsverzeichnis starten. Für den [Build](../../windows/README.md)
und die Prüfungen dieselben FFmpeg-, FFprobe- und MediaInfo-Dateien verwenden.

## Rust und installierte CLI

```powershell
$root = Join-Path $env:LOCALAPPDATA 'Programs/Hoerbuchkloeppler'
$version = (Get-Content "$root/active.json" -Raw | ConvertFrom-Json).active
$app = Join-Path $root "versions/$version"
$env:HBK_MEDIA_TEST_TOOLS = "$app/tools"
$env:HBK_TEST_TOOLS = "$app/tools"
cargo test --locked --manifest-path windows/Cargo.toml --workspace
cargo test --locked --manifest-path windows/Cargo.toml -p hbk-media --test encode -- --ignored
cargo test --locked --manifest-path windows/Cargo.toml -p hbk-playback audio_endpoint_reports_position_and_ends -- --ignored
python tests/windows/verify_cli.py --cli "$root/kloeppler.exe" --ffmpeg "$app/tools/ffmpeg.exe" --ffprobe "$app/tools/ffprobe.exe" --require-cancel --scale --multipart
```

Der letzte Rust-Test setzt ein aktives Standardgerät voraus. Den Gegenfall
`absent_audio_endpoint_fails_before_launching_ffmpeg` nur in einer Sitzung
ohne Ausgabegerät ausführen. Die Konsolenprobe braucht einen gemeinsamen
Konsolenhandle. Sie bricht gezielt eine Prozessgruppe während der
Lautheitsmessung ab und prüft Exitcode, JSONL-Endmeldung, ursprüngliche
Datei, Bereinigung und die vollständige Dekodierung eines zweiten Exports.
`--scale` prüft zusätzlich die natürliche Reihenfolge von 100 und 1.000
separaten WAV-Dateien. Mit `--multipart` kommen zwei je 1.801 Sekunden
lange FLAC-Dateien hinzu. Bei einer Stunde Maximallänge müssen Vorschau
und Export dieselben zwei Namen liefern. Beide Teile werden unabhängig
dekodiert. Die [Audioproben](../parity/README.md) prüfen
Schnittpositionen, 302 Kapitel und die 32-Bit-Zeitgrenze.

## Fenster

In einer entsperrten Testsitzung den eigentlichen GUI-Build starten lassen.
Die Probe bedient die Oberfläche über Windows UI Automation. Sie erstellt
eigene Quelldateien, kann Screenshots schreiben und beendet ihre Testinstanz
bei Bedarf zwangsweise. Nur der Debug-Build wertet `HBK_TEST_PROFILE` aus.
Für Release-Tests daher ein separates Testkonto mit eigenen Einstellungen
verwenden. Vorher andere Instanzen schließen.

```powershell
.\tests\windows\gui-smoke.ps1 -ExePath "$app/Hoerbuchkloeppler.exe" -EvidenceDir "$env:TEMP/HBK-Fenstertest" -Screenshot -Export -TimeoutSeconds 160 -FfprobePath "$app/tools/ffprobe.exe"
```

Zusätzlich mit beiden Systemdesigns bei 100, 125, 150 und 200 Prozent
Skalierung prüfen. Beim Wechsel zwischen Monitoren auf abgeschnittenen
Text, Schaltflächen, Zeilenhöhen und Ziehziele achten. Für den Vergleich
mit macOS die Clientfläche in logischen Pixeln ausrichten. Abweichungen
fester Kanten über zwei logischen Pixeln untersuchen. Native Titelleiste
und unterschiedliche Schriftglättung getrennt beurteilen. Explorer-Drop,
internes Ziehen, Gerätewechsel und Tastaturbedienung gesondert prüfen.

## Projekte zwischen den Systemen

Einen leeren Ordner mit dem Unterordner `Quellen` anlegen. Dort zwei
unterschiedliche, je eine Sekunde lange WAV-Signale mit den Namen
`Teil 2 Ö.wav` und `Teil 10 O'Neil 🎧.wav` erzeugen. Auf dem Mac die
Swift-Prüfung mit dem Debug-Produkt des Core-Pakets linken. Im Beispiel
ist `ref` der Ordner mit Swift-Modul, statischer Bibliothek und Ressourcen,
`ordner` der gemeinsame Elternordner von Projekt und Quellen.

```sh
swiftc -swift-version 6 -parse-as-library -I "$ref" tests/windows/ProjectRoundtrip.swift "$ref/libHoerbuchkloepplerCore.a" -o "$ordner/project-roundtrip-swift"
PACKAGE_RESOURCE_BUNDLE_PATH="$ref" "$ordner/project-roundtrip-swift" write "$ordner"
```

Projekt und Quellen gemeinsam auf Windows kopieren. Der folgende Aufruf
schreibt die geprüfte Fassung daneben. Das Ziel muss frei sein.

```powershell
cargo run --locked --manifest-path windows/Cargo.toml -p hbk-book --example project_roundtrip -- "$ordner/vom-mac.hkproject"
```

Nur `aus-windows.hkproject` zurückkopieren. Den Swift-Aufruf mit
`check` anstelle von `write` wiederholen. Er vergleicht beide Projekte
nach dem Einlesen, verifiziert alle Quellbytes und prüft die Kapitel.

## Installation und Aktualisierung

Die [Paketproben](../../windows/packaging/README.md) behandeln Signatur,
abgebrochenen Download, laufende Prozesse und Rückfall. Der NSIS-Schalter
`HBK_INSTALL_TEST` dient der isolierten Prüfung der Extraktion und der
Starter. Diese Variante überspringt absichtlich Registrierung, Startmenü,
PATH und Deinstallation. Diese Schritte mit dem regulären Setup in einem
frischen Testkonto prüfen.

## Bereinigung auf Windows ARM

Nach dem Ende eines emulierten FFmpeg-Prozesses können seine Programmdateien
noch kurz gesperrt sein. `verify_cli.py` wartet beim Aufräumen begrenzt auf
die Freigabe und wiederholt den Löschversuch. Eine bleibende Sperre muss der
Test als Fehler melden. Das Warten ersetzt keine Prüfung des Prozessendes.
