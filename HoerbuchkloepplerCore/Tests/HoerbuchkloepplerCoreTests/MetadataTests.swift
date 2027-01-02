import Foundation
import Testing
@testable import HoerbuchkloepplerCore
import Darwin

@Suite("Tag-Auswahl und MediaInfo")
@MainActor
struct MetadataTests {
    @Test("Mehrdeutige oder fehlende Tags öffnen die manuelle Auswahl")
    func metadataSelectionDecision() {
        let ambiguous = [
            TagCandidate(type: "Tag", key: "Album", value: "A"),
            TagCandidate(type: "Tag", key: "Title", value: "B")
        ]
        let resolution = MediaInfoService.resolveMetadata(
            currentTitle: "",
            currentAuthor: "",
            titleCandidates: ambiguous,
            authorCandidates: []
        )
        #expect(resolution.title.isEmpty)
        #expect(resolution.author.isEmpty)
        #expect(resolution.shouldShowSelection)
    }

    @Test("Headless nimmt bei mehrdeutigen Tags den ersten Kandidaten statt leer zu bleiben")
    func headlessAmbiguityPrefersFirstCandidate() {
        // Kandidaten-Reihenfolge aus `metadataCandidates`: Album vor Title,
        // Performer vor Album_Performer. Die CLI hat keine Auswahl-UI und muss
        // deshalb selbst entscheiden.
        let resolution = MediaInfoService.resolveMetadata(
            currentTitle: "",
            currentAuthor: "",
            titleCandidates: [
                TagCandidate(type: "MediaInfo", key: "Album", value: "Buchtitel"),
                TagCandidate(type: "MediaInfo", key: "Title", value: "Kapitel 1")
            ],
            authorCandidates: [
                TagCandidate(type: "MediaInfo", key: "Performer", value: "Autor"),
                TagCandidate(type: "MediaInfo", key: "Album_Performer", value: "Verlag")
            ],
            allowsSelectionUI: false
        )
        #expect(resolution.title == "Buchtitel")
        #expect(resolution.author == "Autor")
        #expect(!resolution.shouldShowSelection)
    }

    @Test("Headless ohne brauchbare Kandidaten bleibt leer und verlangt keine Auswahl")
    func headlessWithoutCandidatesStaysEmpty() {
        let resolution = MediaInfoService.resolveMetadata(
            currentTitle: "",
            currentAuthor: "",
            titleCandidates: [],
            authorCandidates: [TagCandidate(type: "MediaInfo", key: "Performer", value: "   ")],
            allowsSelectionUI: false
        )
        #expect(resolution.title.isEmpty)
        #expect(resolution.author.isEmpty)
        #expect(!resolution.shouldShowSelection)
    }

    @Test("Metadatenwerte werden vor der Entscheidung bereinigt")
    func metadataValuesAreNormalized() {
        let resolution = MediaInfoService.resolveMetadata(
            currentTitle: "",
            currentAuthor: "",
            titleCandidates: [
                TagCandidate(type: "Tag", key: "Album", value: " Buch "),
                TagCandidate(type: "Tag", key: "Title", value: "Buch")
            ],
            authorCandidates: [
                TagCandidate(type: "Tag", key: "Artist", value: "   ")
            ]
        )
        #expect(resolution.title == "Buch")
        #expect(resolution.author.isEmpty)
        #expect(resolution.shouldShowSelection)
    }

    @Test("Je ein eindeutiger Tag wird automatisch übernommen")
    func uniqueMetadataIsFilled() {
        let resolution = MediaInfoService.resolveMetadata(
            currentTitle: "",
            currentAuthor: "",
            titleCandidates: [TagCandidate(type: "Tag", key: "Album", value: "Buch")],
            authorCandidates: [TagCandidate(type: "Tag", key: "Artist", value: "Autor")]
        )
        #expect(resolution.title == "Buch")
        #expect(resolution.author == "Autor")
        #expect(!resolution.shouldShowSelection)
    }

    @Test("UTF-16-MediaInfo-JSON wird erst nach erfolgreichem JSON-Parse akzeptiert")
    func utf16MediaInfoJSONIsDecoded() throws {
        let json = """
        {"media":{"track":[{"@type":"General","Album":"Buch","Performer":"Autor"}]}}
        """
        let data = try #require(json.data(using: .utf16))
        let general = try #require(MediaInfoService.decodeGeneralTrack(from: data))

        #expect(general["Album"] as? String == "Buch")
        #expect(general["Performer"] as? String == "Autor")
    }

    @Test("Rohe UTF-16-MediaInfo-Ausgabe wird nicht als MacRoman-Zeichensalat akzeptiert")
    func utf16MediaInfoTextIsDecoded() throws {
        let text = "Titel: Hörbuch"
        let data = try #require(text.data(using: .utf16))

        #expect(MediaInfoService.decodeText(from: data) == text)
    }

    @Test("Latin-1-Rückfall dekodiert Umlaute korrekt statt als MacRoman")
    func isoLatin1MediaInfoOutputPreservesUmlauts() throws {
        let album = "Schnee, der auf Ceran fällt"
        let title = "Begrüßung"
        let author = "Torsten Sträter"
        let json = """
        {"media":{"track":[{"@type":"General","Album":"\(album)","Title":"\(title)","Performer":"\(author)"}]}}
        """
        let jsonData = try #require(json.data(using: .isoLatin1))
        let general = try #require(MediaInfoService.decodeGeneralTrack(from: jsonData))

        #expect(general["Album"] as? String == album)
        #expect(general["Title"] as? String == title)
        #expect(general["Performer"] as? String == author)

        let text = "Album : \(album)\nPerformer : \(author)\n"
        let textData = try #require(text.data(using: .isoLatin1))
        #expect(MediaInfoService.decodeText(from: textData) == text)
    }

    @Test("UTF-8-Umgebung für MediaInfo erzwingt LC_ALL=en_US.UTF-8 über alle Locale-Störungen")
    func utf8EnvironmentOverridesLocaleSafely() {
        let fromEmpty = MediaInfoService.utf8Environment(base: [:])
        #expect(fromEmpty["LC_ALL"] == "en_US.UTF-8")

        let fromBrokenLocale = MediaInfoService.utf8Environment(base: [
            "PATH": "/usr/bin:/bin",
            "LC_ALL": "C",
            "LANG": "invalid_LOCALE",
            "LC_TIME": "invalid_LOCALE"
        ])
        #expect(fromBrokenLocale["PATH"] == "/usr/bin:/bin")
        #expect(fromBrokenLocale["LC_ALL"] == "en_US.UTF-8")
    }

    @Test("Alle MediaInfo-Pfade übergeben LC_ALL=en_US.UTF-8 an den Kindprozess")
    func mediaInfoSubprocessReceivesUTF8Locale() throws {
        let directory = try makeTestDirectory()
        defer { try? FileManager.default.removeItem(at: directory) }
        let fakeTool = directory.appendingPathComponent("fake-mediainfo")
        let dummyFile = directory.appendingPathComponent("01. Begrüßung.mp3")
        try Data().write(to: dummyFile)
        try writeExecutable(fakeTool, """
        #!/bin/sh
        if [ "${LC_ALL:-}" != "en_US.UTF-8" ]; then
          printf 'unexpected locale: LC_ALL=%s\\n' "${LC_ALL:-}" >&2
          exit 2
        fi
        if [ "$1" = "--Output=JSON" ]; then
          printf '{"media":{"track":[{"@type":"General","Album":"Schnee, der auf Ceran fällt","Title":"Begrüßung","Performer":"Torsten Sträter"}]}}\\n'
        else
          printf 'Album : Schnee, der auf Ceran fällt\\nPerformer : Torsten Sträter\\n'
        fi
        """)

        let candidates = try #require(MediaInfoService.readTitleAndAuthor(
            for: dummyFile,
            executableURL: fakeTool,
            context: nil
        ))
        #expect(candidates.titles.map(\.value) == ["Schnee, der auf Ceran fällt", "Begrüßung"])
        #expect(candidates.authors.map(\.value) == ["Torsten Sträter"])

        let context = ConversionContext()
        let rawText = MediaInfoService.readText(
            for: dummyFile,
            executableURL: fakeTool,
            context: context
        )
        #expect(rawText.contains("Schnee, der auf Ceran fällt"))
        #expect(rawText.contains("Torsten Sträter"))

        let staged = ConversionPipeline.readStagedMediaInfo(
            for: dummyFile,
            executableURL: fakeTool,
            context: context
        )
        guard case .output(let stagedText) = staged else {
            Issue.record("Unerwartetes Staging-Ergebnis: \(staged)")
            return
        }
        #expect(stagedText.contains("Schnee, der auf Ceran fällt"))
        #expect(stagedText.contains("Torsten Sträter"))
    }

    @Test("Gemeinsame MediaInfo-Textabfrage trennt Rohausgabe, Trimming und Fehlerfälle")
    func sharedMediaInfoTextQueryPreservesCallerSemantics() throws {
        let directory = try makeTestDirectory()
        defer { try? FileManager.default.removeItem(at: directory) }
        let dummyFile = directory.appendingPathComponent("probe.m4b")
        try Data().write(to: dummyFile)
        let context = ConversionContext()

        let whitespaceTool = directory.appendingPathComponent("whitespace-mediainfo")
        try writeExecutable(whitespaceTool, "#!/bin/sh\nprintf '   \\n'\n")
        #expect(
            MediaInfoService.queryText(for: dummyFile, executableURL: whitespaceTool, context: context)
                == .output("   \n")
        )
        #expect(
            MediaInfoService.readText(for: dummyFile, executableURL: whitespaceTool, context: context)
                == "   \n"
        )
        #expect(
            ConversionPipeline.readStagedMediaInfo(for: dummyFile, executableURL: whitespaceTool, context: context)
                == .empty
        )

        let emptyTool = directory.appendingPathComponent("empty-mediainfo")
        try writeExecutable(emptyTool, "#!/bin/sh\nexit 0\n")
        #expect(
            MediaInfoService.queryText(for: dummyFile, executableURL: emptyTool, context: context)
                == .empty
        )
        #expect(
            MediaInfoService.readText(for: dummyFile, executableURL: emptyTool, context: context)
                == L10n.text("MediaInfo returned no information.")
        )
        #expect(
            ConversionPipeline.readStagedMediaInfo(for: dummyFile, executableURL: emptyTool, context: context)
                == .empty
        )

        let failingTool = directory.appendingPathComponent("failing-mediainfo")
        try writeExecutable(failingTool, "#!/bin/sh\nexit 9\n")
        #expect(
            MediaInfoService.queryText(for: dummyFile, executableURL: failingTool, context: context)
                == .exitStatus(9)
        )
        #expect(
            MediaInfoService.readText(for: dummyFile, executableURL: failingTool, context: context)
                == L10n.text("MediaInfo ended with exit code \(String(9)).")
        )
        #expect(
            ConversionPipeline.readStagedMediaInfo(for: dummyFile, executableURL: failingTool, context: context)
                == .exitStatus(9)
        )
    }

    @Test("Gebündeltes MediaInfo bewahrt Umlaute und Nicht-Latin-1-Zeichen selbst bei kaputter Locale")
    func bundledMediaInfoPreservesUnicodeFromEmptyOrBrokenLocale() throws {
        let mediainfo = try #require(
            ToolLocator.resolveBinaryURL(
                name: "mediainfo",
                bundledURL: ToolLocator.bundledCandidateURL(name: "mediainfo"),
                pathEnvironment: nil,
                fallbackPaths: []
            ),
            "Gebündeltes mediainfo fehlt; zuerst ./build.sh --deps-only ausführen"
        )
        let directory = try makeTestDirectory()
        defer { try? FileManager.default.removeItem(at: directory) }
        let expectedAlbum = "Schnee — Ceran fällt 5€"
        let expectedTitle = "Begrüßung …"
        let expectedAuthor = "Torsten Sträter"
        let mp3 = directory.appendingPathComponent("01. Begrüßung — 5€.mp3")
        try Self.writeMinimalTaggedMP3(
            to: mp3,
            album: expectedAlbum,
            title: expectedTitle,
            artist: expectedAuthor
        )

        let baseEnvironments: [[String: String]] = [
            [:],
            ["LC_ALL": "C"],
            ["LANG": "invalid_LOCALE", "LC_TIME": "invalid_LOCALE", "LC_CTYPE": "C"]
        ]
        for baseEnv in baseEnvironments {
            let env = MediaInfoService.utf8Environment(base: baseEnv)
            let jsonResult = ProcessRunner.capture(
                executableURL: mediainfo,
                arguments: ["--Output=JSON", mp3.path],
                environment: env,
                timeout: 10
            )
            guard case .completed(let jsonStatus, let jsonData) = jsonResult, jsonStatus == 0 else {
                Issue.record("mediainfo JSON fehlgeschlagen: \(String(describing: jsonResult))")
                return
            }
            // Muss bereits direkt als echtes UTF-8 vorliegen; ein Latin-1-Fallback
            // könnte Zeichen außerhalb von Latin-1 („—“, „€“, „…“) nicht retten.
            let utf8JSON = try #require(String(data: jsonData, encoding: .utf8))
            #expect(utf8JSON.contains(expectedAlbum))
            #expect(utf8JSON.contains(expectedTitle))
            #expect(utf8JSON.contains(expectedAuthor))

            let general = try #require(MediaInfoService.decodeGeneralTrack(from: jsonData))
            #expect(general["Album"] as? String == expectedAlbum)
            #expect(general["Title"] as? String == expectedTitle)
            #expect(general["Performer"] as? String == expectedAuthor)

            let textResult = ProcessRunner.capture(
                executableURL: mediainfo,
                arguments: [mp3.path],
                environment: env,
                timeout: 10
            )
            guard case .completed(let textStatus, let textData) = textResult, textStatus == 0 else {
                Issue.record("mediainfo Text fehlgeschlagen: \(String(describing: textResult))")
                return
            }
            let utf8Text = try #require(String(data: textData, encoding: .utf8))
            #expect(utf8Text.contains(expectedAlbum))
            #expect(utf8Text.contains(expectedTitle))
            #expect(utf8Text.contains(expectedAuthor))
        }
    }

    private static func writeMinimalTaggedMP3(
        to url: URL,
        album: String,
        title: String,
        artist: String
    ) throws {
        func utf16LEFrame(_ id: String, value: String) -> Data {
            var payload = Data([0x01, 0xFF, 0xFE])
            for unit in value.utf16 {
                var le = unit.littleEndian
                withUnsafeBytes(of: &le) { payload.append(contentsOf: $0) }
            }
            var frame = Data(id.utf8)
            var size = UInt32(payload.count).bigEndian
            withUnsafeBytes(of: &size) { frame.append(contentsOf: $0) }
            frame.append(contentsOf: [0x00, 0x00])
            frame.append(payload)
            return frame
        }

        var body = Data()
        body.append(utf16LEFrame("TALB", value: album))
        body.append(utf16LEFrame("TIT2", value: title))
        body.append(utf16LEFrame("TPE1", value: artist))
        body.append(utf16LEFrame("TPE2", value: artist))

        var header = Data("ID3".utf8)
        header.append(contentsOf: [0x03, 0x00, 0x00])
        let size = body.count
        header.append(contentsOf: [
            UInt8((size >> 21) & 0x7F),
            UInt8((size >> 14) & 0x7F),
            UInt8((size >> 7) & 0x7F),
            UInt8(size & 0x7F)
        ])

        // Zwei gültige MPEG1-Layer3-Frames (128 kbit/s, 44,1 kHz, 417 Bytes),
        // damit mediainfo die Datei als vollständiges MPEG-Audio erkennt.
        var mpegFrame = Data([0xFF, 0xFB, 0x90, 0x00])
        mpegFrame.append(Data(repeating: 0x00, count: 413))

        var fileData = header
        fileData.append(body)
        fileData.append(mpegFrame)
        fileData.append(mpegFrame)
        try fileData.write(to: url)
    }

    @Test("Eine neue Dateiinfo beendet den alten MediaInfo-Prozess")
    func newerMediaInfoRequestTerminatesPreviousProcess() async throws {
        let directory = try makeTestDirectory()
        defer { try? FileManager.default.removeItem(at: directory) }
        let pidFile = directory.appendingPathComponent("media-info.pid")
        let slowTool = directory.appendingPathComponent("langsam")
        let fastTool = directory.appendingPathComponent("schnell")
        // Die PID atomar einsetzen: `> "$1"` legt die Datei schon vor dem
        // Schreiben an, und der Test las sie unter Last als leeren String.
        try writeExecutable(slowTool, """
        #!/bin/sh
        printf '%s' "$$" > "$1.neu"
        mv "$1.neu" "$1"
        trap 'exit 0' TERM INT
        while :; do /bin/sleep 1; done
        """)
        try writeExecutable(fastTool, """
        #!/bin/sh
        printf 'Neue Datei\\n'
        """)

        let session = ConversionSession(settings: AudioSettings())
        session.mediaInfoExecutableProvider = { slowTool }
        session.fetchRawMediaInfo(for: AudioFile(
            url: pidFile,
            startTime: 0,
            duration: 1,
            chapterTitle: "Alt"
        ))

        // Auf eine LESBARE PID warten, nicht nur auf die Existenz der Datei.
        // Ein ausgelasteter Mac braucht bis zum Start des Werkzeugs länger als
        // die vorherigen zwei Sekunden.
        let startDeadline = Date().addingTimeInterval(20)
        var startedPID: pid_t?
        while startedPID == nil, Date() < startDeadline {
            startedPID = (try? String(contentsOf: pidFile, encoding: .utf8))
                .flatMap { pid_t($0.trimmingCharacters(in: .whitespacesAndNewlines)) }
            if startedPID == nil { try await Task.sleep(for: .milliseconds(10)) }
        }
        let oldPID = try #require(startedPID)
        defer {
            if Darwin.kill(oldPID, 0) == 0 {
                _ = Darwin.kill(oldPID, SIGKILL)
            }
        }

        session.mediaInfoExecutableProvider = { fastTool }
        session.fetchRawMediaInfo(for: AudioFile(
            url: directory.appendingPathComponent("neu.m4b"),
            startTime: 0,
            duration: 1,
            chapterTitle: "Neu"
        ))

        let resultDeadline = Date().addingTimeInterval(20)
        while session.isFetchingInfo, Date() < resultDeadline {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(session.selectedFileInfoText.contains("Neue Datei"))

        let exitDeadline = Date().addingTimeInterval(20)
        while Darwin.kill(oldPID, 0) == 0, Date() < exitDeadline {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(Darwin.kill(oldPID, 0) == -1 && errno == ESRCH)
    }
}
