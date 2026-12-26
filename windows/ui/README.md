# Windows-Oberfläche

Der Tauri-Host lädt `index.html`. Die statischen ES-Module benötigen keinen Paketmanager. Der Host stellt den Fenstertitel, die Systemdialoge und die Dateisystemaktionen bereit. [Protokoll](protocol.md)

Für das lokale, rein visuelle Muster vom Repository aus `node windows/ui/dev/server.mjs` starten. `http://127.0.0.1:8080/` zeigt den Leerzustand, `http://127.0.0.1:8080/?filled` öffnet Beispielkapitel. Aktionen arbeiten nur im Browser-Speicher. Wiedergabe, Export und Updates sind dort simuliert.

Die Referenzmaße aus SwiftUI sind in logischen CSS-Pixeln angelegt. Die Oberfläche nutzt Segoe UI Variable, wenn verfügbar, und übernimmt das helle oder dunkle Systemdesign.
