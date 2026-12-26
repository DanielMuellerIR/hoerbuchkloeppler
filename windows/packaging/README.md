# Windows-Paket und privater Updatekanal

Der NSIS-Installer richtet Hörbuchklöppler für den aktuellen Benutzer unter
%LOCALAPPDATA%\Programs\Hoerbuchkloeppler ein. GUI- und CLI-Starter verwenden
denselben aktiven Versionsverweis. Projekte und Einstellungen liegen außerhalb
des Installationsordners. Das Startmenü verwendet den stabilen Starter. Bei
Bedarf lässt sich sein Ordner dem Benutzer-PATH hinzufügen. Die laufende Shell
übernimmt PATH-Änderungen erst bei einem Neustart.

## Paket aus vorhandenen Builds erstellen

Aus dem Repository mit Python 3.11 oder neuer und für das Setup mit NSIS 3
ausführen. Windows braucht eine nutzbare WebView2-Laufzeit. Daher muss die
Laufzeitprüfung der Produkt-GUI auch WebView2 berücksichtigen.

```powershell
$update = 'windows/Cargo.toml'
cargo build --manifest-path $update --package hbk-update --locked --target x86_64-pc-windows-msvc --release --bins --offline
$helpers = 'windows/target/x86_64-pc-windows-msvc/release'
python windows/packaging/package.py --gui $gui --cli $cli --tools $tools --provenance $provenance --licenses $licenses --helpers $helpers --output $output
```

Der Pfad zu den Helfern folgt dem Cargo-Target-Ordner des Builds. Ohne
`--helpers` entsteht nur das versionsgebundene ZIP. Die Produktversion
kommt standardmäßig aus VERSION. Alle Dateien in [tool-files.txt](tool-files.txt)
müssen als x64-Programme oder DLLs im Werkzeugordner liegen. Jede Datei
braucht in der Provenienz-JSON die Felder `source` (HTTPS-Adresse),
`version` und `sha256` (Kleinbuchstaben). Lizenzdateien im Paket als
TXT-Dateien mit Buchstaben, Ziffern, Bindestrich oder Unterstrich im Namen
ablegen. `tools-provenance.txt` wird aus der JSON-Datei erzeugt. Falls
Authenticode eingesetzt wird, die Produktprogramme vor dem Packen signieren.
Die Update-Signatur wird anschließend für das fertige Paket erzeugt.

## Signierte A/B-Probe mit echten Programmen über SSH

GUI und CLI jeweils für A und B bauen. Beim Aufruf mit
`--hbk-install-health` müssen beide Programme nach ihrer Laufzeitprüfung
`HBK-HEALTH <Version>` auf stdout ausgeben und mit Status 0 enden.
Die Probe benötigt Python 3.11 oder neuer, Minisign, einen privaten
NTFS-Arbeitsordner und einen kurzlebigen localhost-Zertifikatsatz (PEM).
Das Schlüsselpaar für die Updates erzeugt und entfernt der Prüflauf selbst.

```powershell
cargo build --manifest-path $update --package hbk-update --locked --target x86_64-pc-windows-msvc --release --bins --offline --features windows-probe
python windows/packaging/check-update.py --helpers $helpers --a-gui $aGui --a-cli $aCli --a-version $a --b-gui $bGui --b-cli $bCli --b-version $b --tools $tools --provenance $provenance --licenses $licenses --minisign $minisign --tls-cert $tlsCert --tls-key $tlsKey --work-dir $work
```

Der folgende OpenSSL-Aufruf erzeugt ein passendes selbstsigniertes
Testzertifikat. Beide PEM-Dateien geschützt ablegen und nach dem Test
löschen. Für diese Probe wird kein Zertifikat in Windows importiert.

```sh
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=127.0.0.1 \
  -addext subjectAltName=IP:127.0.0.1 -keyout probe-key.pem -out probe-cert.pem
```

Der Prüflauf erstellt eigene ZIPs und einen temporären HTTPS-Server
auf 127.0.0.1. Die Proben-CA gilt ausschließlich für diesen Loopback-Zugriff.
Er kopiert die echten Starter und den Helfer in einen eigenen Testordner,
verwendet deren normalen Update- und Rückfallcode und prüft beide Versionen
über die Health-Aufrufe. Die Prüfung umfasst die aktive Laufzeitsperre,
manipulierte oder abgebrochene Pakete, den Erfolg A → B und den Rückfall
auf A bei fehlender GUI-EXE in B. Die NSIS-Installation, Registry,
Benutzer-PATH und ein interaktiv sichtbares Fenster werden getrennt
geprüft. Für auszuliefernde Helfer ohne `windows-probe` bauen.

Wenn der Cross-Build WebView2Loader.dll oder libunwind.dll benötigt, die
entsprechende x64-Datei neben das jeweilige GUI-Programm legen. Das Paket
übernimmt diese Dateien. Der NSIS-Installer setzt eigenständig lauffähige
Starter und einen eigenständig lauffähigen Wartungshelfer voraus. Beim
LLVM-MinGW-Build die Unwind-Laufzeit dafür statisch linken.


## Isolierte Versionsprobe

Die drei Testdateien mit 0.0.1, 0.0.2 und 0.0.3 sind Eingaben für
`--version-file` in einem privaten Ausgabeverzeichnis. Die Produktversion
in VERSION bleibt dabei unberührt. Einen separaten Windows-Testbenutzer
und einen isolierten HTTPS-Server mit einer von Windows akzeptierten
Vertrauenskette verwenden. Zugriff über ein geschütztes Netz einrichten.
Minisign-Schlüsseldatei außerhalb des Repositorys und HTTPS-Verzeichnisses
ablegen. Für die Probe mit vorhandenem Minisign einen separaten Schlüssel
erzeugen, etwa mit `minisign -G -p test.pub -s test.key`.

```powershell
$env:HBK_UPDATE_FEED = 'https://updates.example.test/private/feed.json'
$env:HBK_UPDATE_PUBLIC_KEY = (Get-Content $publicTestKey)[1]
$env:HBK_PROBE_VERSION = '0.0.1'
cargo build --manifest-path $update --package hbk-update --locked --target x86_64-pc-windows-msvc --release --offline --bins --example hbk-version-probe
$probe = Join-Path $helpers 'examples/hbk-version-probe.exe'
python windows/packaging/package.py --gui $probe --cli $probe --tools $tools --provenance $provenance --licenses $licenses --helpers $helpers --version-file $aVersion --output $output
$env:HBK_PROBE_VERSION = '0.0.2'
cargo build --manifest-path $update --package hbk-update --locked --target x86_64-pc-windows-msvc --release --offline --example hbk-version-probe
python windows/packaging/package.py --gui $probe --cli $probe --tools $tools --provenance $provenance --licenses $licenses --version-file $bVersion --output $output
python windows/packaging/sign-feed.py --key-file $secretTestKey --payload $bZip --feed-url $env:HBK_UPDATE_FEED --notes $notes --output $feedJson
```

Die beiden Build-Variablen für den Updatekanal müssen bei Produkt-GUI
und Installationshelfer denselben Wert haben. Ohne beide Variablen ist
keine Updatequelle eingerichtet. Die geheimen Schlüssel bleiben beim
Signierwerkzeug. Manifest und Paket signieren und ausschließlich in der privaten Umgebung
bereitstellen. Das Manifest enthält die Versionshinweise.
Die Paketadresse muss im HTTPS-Ordner des Manifests liegen und den Namen
`Hoerbuchkloeppler-<Version>-x64.zip` tragen.

A im Testkonto installieren und nur B samt Feed im isolierten
HTTPS-Verzeichnis bereitstellen. Den ersten Versuch mit abgewähltem
PATH durchführen.

```powershell
$root = Join-Path $env:LOCALAPPDATA 'Programs/Hoerbuchkloeppler'
$cli = Join-Path $root 'kloeppler.exe'
$marker = Join-Path $output 'cli-ready.txt'
& $cli --version                          # 0.0.1
& $cli --hold $marker                     # erstes Fenster, wartet 30 Sekunden
# Im zweiten Fenster nach Erscheinen der Markerdatei:
& $cli --apply-test-update                 # ausdrückliche Zustimmung für die Probe
# Der Helfer meldet die belegte Installation. Nach Ende von --hold:
& $cli --version                          # weiterhin 0.0.1
& $cli --apply-test-update
# Sobald der neu gestartete GUI-Prüfstand läuft:
Get-Content "$root/versions/0.0.2/probe-started.txt"   # 0.0.2
& $cli --version                          # ebenfalls 0.0.2
```

Der Starter wartet höchstens 30 Sekunden auf das Bereitschaftssignal der GUI.
Ein Ende vor dem Signal gilt als Fehlstart. Nach Rückfall auf die geprüfte
Vorversion bleibt der fehlgestartete Stand neben der Installation unter `Hoerbuchkloeppler-fehlstart-…/`
für die Diagnose erhalten. Ein neuer Versuch kann denselben Versionsnamen
wieder belegen. Ist der Ordner gesperrt, startet die Vorversion trotzdem
mit den ursprünglichen Argumenten. Der Starter meldet die fehlgeschlagene
Verschiebung separat. Vor einem erneuten Versuch die Sperre aufheben und
den gemeldeten, inaktiven Stand zur Diagnose außerhalb der Installation sichern.

Die Probe meldet den erfolgreichen GUI-Start zusätzlich über eine Markerdatei.
Diese Datei stammt vom Prüfstand und darf bei der Deinstallation als
zusätzliche Datei erhalten bleiben. Beim Produkttest das echte Fenster
und die wirkliche CLI prüfen.

| Fall | Eingriff | Erwartung |
|---|---|---|
| Falscher Testschlüssel | Feed mit einem zweiten Schlüssel signieren | Kein Angebot, A bleibt aktiv |
| Geändertes Manifest | Nach dem Signieren die Versionshinweise im Feld payload ändern | Manifestprüfung scheitert |
| Geändertes oder gekürztes Paket | Bytes am bereitgestellten ZIP ändern oder Übertragung abbrechen | Keine Umschaltung, A bleibt startbar |
| Falsche Architektur | Manifest mit arch aarch64 signieren | Angebot wird zurückgewiesen |
| Gleich oder älter | Nach dem Wechsel das aktuelle oder ältere Paket gültig anbieten | Kein Angebot |
| Platzmangel | Ausgabefreiraum im isolierten NTFS-Testvolume begrenzen | A bleibt aktiv und startbar |
| Belegte EXE | CLI oder GUI mit --hold starten und die Installation bestätigen | A bleibt während der laufenden Arbeit aktiv |
| Defekte B-Laufzeit | Probe B mit HBK_PROBE_FAILURE=health bauen, packen und signieren | A bleibt aktiv |
| Fehler nach Umschaltung | Nach A → B ein gültiges C-Paket mit HBK_PROBE_FAILURE=startup bauen, packen und signieren | Bei gescheitertem GUI-Start werden B und dessen CLI wieder aktiv |
| Benutzer-PATH | Pfad vor und nach Installieren mit abgewähltem PATH vergleichen. Im zweiten Durchgang freiwillig aktivieren | Ohne Auswahl bleibt der Pfad gleich. Beim Deinstallieren verschwindet nur der eigene Eintrag |
| Deinstallation | Fremde Testdatei im Versionsordner und Projekt außerhalb des Installationsordners ablegen | Beide Dateien bleiben vorhanden |

Vor jeder erneuten Probe Ausgangsversion und Feed prüfen. Nach Abschluss
Testkonto oder Probe-Marker, Testfeed und Testschlüssel bereinigen. Für die
Abnahme zusätzlich den Produktinstaller auf einer sauberen Windows-11-
Installation ohne Entwicklerwerkzeuge und ohne Medienprogramme im normalen
PATH ausführen. Die Registrierung unter „Installierte Apps“ trägt die
Installerversion. Der aktuell aktive Stand steht in `active.json`.

Die Produkt-GUI sperrt vor `Config::handoff` neue Aktionen, prüft alle
Fenster und setzt eine ausdrückliche Zustimmung voraus. Danach beendet sie sich.
Der unabhängige Helfer prüft das bestätigte Manifest und das Paket erneut,
holt die gemeinsame exklusive Sperre und startet GUI und CLI aus der
neuen Fassung zur Laufzeitprobe. Die CLI erledigt im normalen Betrieb
keine Netzwerkabfragen. Einmal installiert, bleibt der Helfer stabil.
Geänderte Helfer oder öffentliche Schlüssel brauchen einen vollständigen
Installer. Der vollständige Installer setzt einen freien Installationsordner
voraus. Ältere Starter legten bei einem Rückfall Diagnoseordner unter
`versions/fehlstart-…` an. Bleibt der Installationsordner nach der
Deinstallation belegt, zuerst alle Starter und Prozesse beenden. Den
verbliebenen Ordner auf eigene Dateien prüfen und als Ganzes unter einem
freien Namen neben die Installation verschieben. Erst danach das neue
Setup ausführen. Die gesicherten Dateien bleiben so erhalten.
