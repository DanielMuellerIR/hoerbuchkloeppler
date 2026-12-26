# Medienparität

`audio_probe.py` braucht Python 3, FFmpeg und ffprobe und legt nur
vorübergehende Dateien an. Die Standardprobe schneidet drei tatsächlich
versetzte WAV-Quellen mit Umlauten, Emoji und Apostroph im Dateinamen und
ändert ihre Reihenfolge. `--silence` prüft zusätzlich 100 ms leises PCM
am Anfang des mittleren Kapitels. Eine vollständig abgedeckte Quelle prüft
den Direktweg. Bei 302 Kapiteln prüft die Probe jede Marke und jeden dekodierten
Tonwechsel. Die Ausgabe enthält das dekodierte Sampleende und das Paketende
getrennt von der Containerdauer.

```text
python3 tests/parity/audio_probe.py
python3 tests/parity/audio_probe.py --silence
python3 tests/parity/audio_probe.py --profile detail
python3 tests/parity/audio_probe.py --profile stereo
python3 tests/parity/audio_probe.py --chapters 302
python3 tests/parity/audio_probe.py --chapters 302 --rust-cli /Pfad/zu/kloeppler
python3 tests/parity/audio_probe.py --sample-boundary
python3 tests/parity/audio_probe.py --encoder aac_at --mac-cli /Pfad/zu/kloeppler
```

Auf Windows funktioniert dieselbe Probe mit `python` und bei Bedarf
`--ffmpeg C:\Werkzeuge\ffmpeg.exe --ffprobe C:\Werkzeuge\ffprobe.exe`.

Die Kurzprobe prüft Kapitelzahl, Titel und Reihenfolge, ≤1,1 ms Abweichung
bei Kapitelmarken, AAC-LC, Abtastrate, Kanäle, Tags, eingebettetes Cover,
MP4-Index vor den Audiodaten und vollständige Dekodierung. Für den nativen
Encoder gelten maximal 2.048 Samples Differenz bei der Audiodauer und
bei einem detektierten Tonwechsel. Das Messfenster der Tonprojektion
beträgt 10 ms bei 5 ms Schrittweite. Die lange Samplegrenze prüft AAC
bei 32 kHz unmittelbar unter und über 2³² Samples mit vollständiger
Dekodierung. Dabei werden stille AAC-Rahmen wiederholt. Die Probe dauert
deutlich länger als der Kapiteltest. Die Standard-Filmzeitbasis von 1 kHz
ist dabei entscheidend. Im Gegenversuch mit 32 kHz Filmzeitbasis las
FFmpeg 9.1 oberhalb der Grenze ungültige Kapitelgrenzen zurück. Die
Audiozeitbasis von 32 kHz blieb korrekt.

## Vorlauf und Padding

Bei 32 kHz und 48 kbit/s erzeugt Apple CVBR 2.112 Vorlaufsamples und
FFmpeg AAC 1.024. Eine durchgehende M4B blendet den Vorlauf über die
Edit-Liste aus. Die Apple-Referenz-CLI 1.4.46 (`0da9872`) dekodierte
im Standardmodus 69.088 Sollsamples. Ihr Parallelmodus dekodierte 75.680
Samples. Trotz passender Kapitelmarken verschoben sich dort der zweite und
dritte Ton um 3.072 und 5.632 Samples.

Die native Probe kodiert Blockgrenzen im Raster von 1.024 Samples mit
Kontext aus benachbartem PCM. Sie entfernt je Block die Kontextpakete
einschließlich der zusätzlichen Vorlaufrahmen. Der erste Vorlaufrahmen
bleibt für den Decoder erhalten und wird per Edit-Liste übersprungen.
Beim kurzen Kompakttest mit FFmpeg 9.1 auf macOS endete der Standardexport
bei 69.088 Samples, der parallele bei 69.632 Samples. Die gemessenen
Tonoffsets waren in beiden 0, +32 und −128 Samples. Der parallele Export
hat dabei 544 Füllsamples am Buchende.

Die Tonprobe misst Zeitlage und Containerstruktur. Sprachqualität und
Hörbarkeit an den AAC-Blocknähten benötigen zusätzlich den Hörvergleich
mit Sprache. Ein echtes Langbuch bleibt ein eigener Abnahmelauf.

## Medienkern

Die Rust-Integration nutzt die Zielreservierung der Plattform-Schicht
und prüft Standard und Parallel, Lautheitsmessung, Metadaten und Cover.
Der 302-Kapitel-Fall kontrolliert zusätzlich dekodierte Tonwechsel an
Anfang, Mitte und Ende. Der Direktfall prüft auch den Abbruch mit
vorhandener Ausgabedatei und weist eine Quelle als Ausgabeziel zurück.

```text
cargo test --offline -p hbk-media -- --ignored
```

Dazu `HBK_MEDIA_TEST_TOOLS` auf das vorhandene Verzeichnis mit FFmpeg
und ffprobe setzen.
