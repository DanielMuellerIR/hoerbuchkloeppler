import Foundation
import Testing
@testable import HoerbuchkloepplerCore

@Suite("M4A mit eingebetteten Kapiteln")
struct M4AChapterTests {
    @Test("GUI-Import erhält Titel und Startzeiten aus einer AAC-Datei")
    @MainActor
    func importM4AChapters() async throws {
        let directory = try makeTestDirectory()
        defer { try? FileManager.default.removeItem(at: directory) }
        let source = directory.appendingPathComponent("Buch.m4a")
        let metadata = directory.appendingPathComponent("marks.txt")
        let titles = ["Anfang", "Mitte", "Ende"]
        let marks = titles.enumerated().map { index, title in
            "[CHAPTER]\nTIMEBASE=1/1000\nSTART=\(index * 1000)\nEND=\((index + 1) * 1000)\ntitle=\(title)\n"
        }
        try (";FFMETADATA1\n" + marks.joined()).write(to: metadata, atomically: true, encoding: .utf8)
        let ffmpeg = try #require(ToolLocator.binaryURL(name: "ffmpeg"))
        let result = ProcessRunner.capture(
            executableURL: ffmpeg,
            arguments: ["-nostdin", "-v", "error", "-f", "lavfi", "-i", "sine=duration=3",
                        "-i", metadata.path, "-map_chapters", "1", "-c:a", "aac", source.path],
            timeout: 15
        )
        guard case .completed(0, _) = result else {
            Issue.record("M4A-Fixture konnte nicht erzeugt werden: \(result)")
            return
        }

        let session = ConversionSession(settings: AudioSettings(normalizeLoudness: true))
        await session.importURLs([source])
        try #require(session.audioFiles.map(\.chapterTitle) == titles)
        #expect(session.audioFiles.map(\.startTime) == [0, 1, 2])

        let output = directory.appendingPathComponent("Export.m4b")
        func plan(_ files: [AudioFile]) -> ConversionPlan {
            ConversionPlanner.makePlan(files: files, outputURL: output, maxDurationHours: nil)
        }
        let files = session.audioFiles
        #expect(plan(Array(files.dropLast())).directSource == nil)
        #expect(plan(Array(files.dropFirst())).directSource == nil)
        #expect(plan([files[0], files[2]]).directSource == nil)
        #expect(plan([files[0], files[2], files[1]]).directSource == nil)
        #expect(plan([files[0], files[1], files[1], files[2]]).directSource == nil)

        // Nur eine Marke setzen oder entfernen verändert den Ton nicht.
        session.splitChapter(id: files[0].id, at: 0.5)
        try #require(session.audioFiles.count == 4)
        #expect(plan(session.audioFiles).directSource == files[0].url)
        session.mergeChapterWithNext(id: session.audioFiles[0].id)
        try #require(session.audioFiles.count == 3)
        #expect(plan(session.audioFiles).directSource == files[0].url)

        session.renameChapter(id: files[1].id, title: "Neuer Titel")
        session.embeddedCoverData = try onePixelPNGData()
        let export = plan(session.audioFiles)
        try #require(export.directSource == files[0].url)
        #expect(ConversionPreview(plan: export, settings: session.settings).tempBytes == 32 * 1024 * 1024)
        guard case .started = FFmpegWrapper.convert(session: session, plan: export) else {
            Issue.record("Direktkodierung konnte nicht starten")
            return
        }
        guard await waitForConversion(session) else { return }
        try #require(session.lastConversionSucceeded == true)
        let reimport = ConversionSession(settings: AudioSettings())
        await reimport.importFiles([output])
        #expect(reimport.audioFiles.map(\.chapterTitle) == ["Anfang", "Neuer Titel", "Ende"])
        #expect(reimport.coverImage != nil)

        try Data("Anderer Inhalt".utf8).write(to: source, options: .atomic)
        #expect(plan(files).directSource == nil)
    }
}
