# Schnittstelle der Windows-Oberfläche

Die Oberfläche registriert zuerst `window.__TAURI__.webviewWindow.getCurrentWebviewWindow().listen("state", …)` und ruft dann `window.__TAURI__.core.invoke("dispatch", {request: {action: "getState"}})` auf. Die Antwort jeder Aktion ist ein vollständiger Zustand (oder null, wenn der Host anschließend ein Ereignis sendet). Das Ereignis `state` wird nur an das jeweilige WebView-Fenster gesendet. Es enthält den vollständigen Zustand oder bei `partial: true` die Revision und nur die geänderte Wiedergabe bzw. Konvertierung. Die monoton steigende `revision` ordnet Vollzustände, Wiedergabe und Konvertierung. Ein verspäteter Vollzustand übernimmt neuere Teilwerte, falls diese bereits angekommen sind. Fehler der Aktion werden als abgelehntes Promise mit lesbarem Text gemeldet.

## Zustand

- `chapters: [{id: string, title: string, name: string, duration: number, canMergeNext: boolean}]`. Zeiten in Sekunden. Kennungen bleiben beim Sortieren stabil.
- `metadata: {title, author, genre, narrator, series, volumeNumber, language}`. Alle Werte sind Strings. `cover: string|null` enthält eine für den WebView geeignete Bild-URL, z. B. eine Data-URL.
- `settings: {isMono, bitrate, sampleRate, importWorkerLimit, workerLimit, useParallelEncoding, analyzeLoudness, normalizeLoudness, maxDurationHours, automaticUpdates}`. Bitrate ist als String mit k angegeben, Hz und Limits als Zahl, `workerLimit` und `maxDurationHours` können null sein. Optionale `bitrateOptions: string[]` und `sampleRateOptions: number[]` enthalten die tatsächlich unterstützten Werte.
- `tools: {ffmpeg, ffprobe, mediaInfo}`. Ein Werkzeug enthält optional `{available: boolean, text: string}`.
- Optional `canExport, canOpenCLI: boolean`, `cliHelp: string` und `busy: string|null` für eine abbrechbare Exportvorbereitung.
- `dirty, canUndo, canRedo: boolean`, optional `projectPath: string|null`.
- `playback: {id, position, playing}|null`. Position relativ zum Kapitel in Sekunden.
- `import: {active, completed, total, detail, issues: [{path,reason}]}`.
- `candidates: {title: [{key,value,type}], author: [{key,value,type}]}|null`. Nicht-null öffnet die Metadatenauswahl automatisch. Der Host leert den Wert nach Bestätigung.
- `fileInfo: {id,text,loading}|null`.
- `outputPreview: {chapterCount,duration,outputPaths,tempBytes,targetBytes,tempVolume,targetVolume,availableTempBytes,availableTargetBytes,sharesVolume}|null`.
- `conversion: {active, phase, progress, logs: [{text,level}], outputs: string[], succeeded: boolean|null, segments: [{index,name,progress}]}|null`. Fortschritt 0…1, null ist unbestimmt. Das Protokoll bleibt bis zum Schließen sichtbar.
- Optional `updatesSupported: boolean`. `false` blendet die Update-Suche und ihre Einstellungen aus.
- `update: {status,version,notes,bytes,progress,message}|null`. Statuswerte: `checking`, `available`, `current`, `unconfigured`, `downloading`, `ready`, `error`. Fortschritt 0…1.
- `alert: {title,message,confirmLabel}|null`. Ist `confirmLabel` vorhanden, zeigt der Dialog zusätzlich eine Bestätigung an.

Fehlende optionale Werte werden neutral dargestellt. Kapitel-Auswahl, Titelpräfix, Dialogeinstellungen und Fokus verwaltet die Oberfläche lokal.

## Aktionen und Felder

| action | Weitere Felder | Bedeutung |
|---|---|---|
| newWindow | | Eigenes Fenster mit unabhängiger Sitzung öffnen |
| markDirty | | Ungespeicherte Eingabe vor dem Fokuswechsel vormerken |
| getState | | Initialer Zustand |
| confirmClose | | Schließanforderung nach dem Speichern der ausstehenden Feldeingaben an den Host zurückgeben |
| openProject | optional path | Projekt öffnen, ohne Pfad per Dialog |
| saveProject | | Projekt speichern, ggf. nativer Dialog |
| saveProjectAs | | Projekt unter anderem Namen speichern |
| importFiles, importFolders | | Native Mehrfachauswahl für Audioquellen |
| importPaths | paths: string[] | Dateien und Verzeichnisse aus nativem Tauri-Drop importieren |
| cancelImport | | Import abbrechen |
| chooseCover, removeCover | | Deckblatt wählen bzw. entfernen |
| setCoverPath | path | Gedroppte Bilddatei als Deckblatt |
| setMetadata | field, value | Einzelnes Feld setzen |
| dismissCandidates | | Metadatenauswahl abschließen |
| setChapterTitle | id, title | Kapitel umbenennen |
| numberChapters | ids, prefix | Kapitel in Projekt-Reihenfolge nummerieren |
| moveChapters | ids, direction | Auswahl um eine Position verschieben, −1 bzw. +1 |
| reorderChapters | ids, beforeId | Auswahl vor die Ziel-Kennung oder ans Ende (null) verschieben |
| splitChapter | id, position | Kapitel an der Position teilen |
| mergeChapters | ids | Einzel-Auswahl mit dem unmittelbar folgenden Abschnitt zusammenführen |
| deleteChapters | ids | Kapitel löschen |
| undo, redo | | Kapitelbearbeitung rückgängig machen bzw. wiederholen |
| togglePlayback | id | Kapitel anhören oder anhalten |
| seekPlayback | id, position | Kapitelposition setzen |
| stopPlayback | | Wiedergabe beenden |
| showFileInfo | id | Datei-Details laden |
| setSettings | settings | Einstellungen speichern |
| prepareExport | | Ziel per nativem Dialog wählen und Ausgabevorschau erzeugen |
| cancelWork | | Laufende Exportvorbereitung abbrechen |
| dismissOutputPreview, startExport, cancelExport, dismissConversion | confirmed bei startExport | Bestehende Ziele aus outputPreview.replace verlangen eine explizite Bestätigung. |
| revealOutput | path | Datei im Explorer zeigen |
| copyText | text | Text in die Zwischenablage kopieren |
| openCLI | | CLI öffnen |
| checkUpdates | | Manuelle Updatesuche |
| dismissUpdate, skipUpdate, installUpdate, restartForUpdate | | Entscheidungen zum Update |
| dismissAlert | confirmed: boolean | Host-Dialog abschließen |

Tauri muss die Ereignis-Abonnements erlauben. Bei `request-close` beendet die UI die aktive Feldeingabe und reiht `confirmClose` nach den ausstehenden Schreibaktionen ein. Der Host prüft anschließend, ob er das Fenster schließen oder nachfragen soll. Die UI liest native Drop-Ereignisse mit `window.__TAURI__.webview.getCurrentWebview().onDragDropEvent(…)`. Die Koordinaten zum Treffer-Test werden durch `devicePixelRatio` geteilt. Die Drop-Kategorien ordnet die UI dem Coverbereich bzw. der Hauptfläche zu.
