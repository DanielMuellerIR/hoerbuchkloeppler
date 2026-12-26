import Foundation
import HoerbuchkloepplerCore

// Mit dem vorhandenen macOS-Core-Artefakt linken. Import, Abschnittsbearbeitung,
// Projektwriter, Projektleser und Quellprüfung laufen über die Produkt-API.
@main
struct ProjectRoundtrip {
    private static let titles = ["Rückweg #=; 🎧", "O'Neil – Anfang", "Weiter"]

    static func main() async throws {
        let arguments = CommandLine.arguments
        guard arguments.count == 3 else {
            throw ProjectError.invalid("Aufruf: project-roundtrip-swift write|check <Fixture-Ordner>")
        }
        let directory = URL(fileURLWithPath: arguments[2], isDirectory: true)
        switch arguments[1] {
        case "write":
            try await write(in: directory)
        case "check":
            try await check(in: directory)
        default:
            throw ProjectError.invalid("Erwartet wird write oder check.")
        }
    }

    @MainActor
    private static func write(in directory: URL) async throws {
        let sources = directory.appendingPathComponent("Quellen", isDirectory: true)
        let first = sources.appendingPathComponent("Teil 2 Ö.wav")
        let second = sources.appendingPathComponent("Teil 10 O'Neil 🎧.wav")
        let destination = directory.appendingPathComponent("vom-mac.hkproject")
        guard !FileManager.default.fileExists(atPath: destination.path) else {
            throw ProjectError.invalid("Die Mac-Prüfdatei existiert bereits.")
        }
        let session = ConversionSession(settings: AudioSettings(
            isMono: false, bitrate: "64k", sampleRate: 44_100, maxDurationHours: 2,
            useParallelEncoding: false, workerLimit: 2, importWorkerLimit: 3
        ))
        await session.importFiles([second, first], analyzeArtwork: false)
        guard session.lastImportFailures.isEmpty, session.audioFiles.count == 2 else {
            throw ProjectError.invalid("Der echte Swift-Import muss beide WAV-Dateien lesen.")
        }
        session.splitChapter(id: session.audioFiles[1].id, at: 0.4)
        guard session.audioFiles.count == titles.count else {
            throw ProjectError.invalid("Der Swift-Schnitt muss drei Abschnitte erzeugen.")
        }
        for (file, title) in zip(session.audioFiles, titles) {
            session.renameChapter(id: file.id, title: title)
        }
        session.title = "Hörbuch „Ö“ 🎧"
        session.author = ""
        session.genre = ""
        session.narrator = "O’Neil"
        session.series = "Reihe #2"
        session.volumeNumber = "2"
        session.language = "de"
        session.removeCover()
        try await session.saveProjectAsync(to: destination)
        try await readAndCheck(destination)
        print(destination.path)
    }

    @MainActor
    private static func check(in directory: URL) async throws {
        let original = directory.appendingPathComponent("vom-mac.hkproject")
        let windows = directory.appendingPathComponent("aus-windows.hkproject")
        try await readAndCheck(original)
        try await readAndCheck(windows)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        let swiftData = try encoder.encode(AudiobookProject.read(from: original))
        let windowsData = try encoder.encode(AudiobookProject.read(from: windows))
        // NTFS kann die gleiche relative Datei nach der Übertragung in NFC
        // statt NFD führen. Swift vergleicht Zeichenketten kanonisch äquivalent.
        guard String(decoding: swiftData, as: UTF8.self) == String(decoding: windowsData, as: UTF8.self) else {
            throw ProjectError.invalid("Die beiden vom Swift-Leser normalisierten Projekte unterscheiden sich.")
        }
        print("OK: Mac → Windows → Mac, identisches Projekt mit geprüften Quellen")
    }

    @MainActor
    private static func readAndCheck(_ url: URL) async throws {
        let project = try AudiobookProject.read(from: url)
        guard project.sources.count == 2,
              project.sources.allSatisfy({ $0.location.isRelative && $0.readLocation.isRelative }) else {
            throw ProjectError.invalid("Erwartet werden zwei relative Quellen.")
        }
        let session = ConversionSession(settings: AudioSettings())
        try await session.openProjectAsync(from: url)
        try await session.verifyProjectSources()
        guard session.projectSourceIssues.isEmpty,
              session.audioFiles.map(\.chapterTitle) == titles else {
            throw ProjectError.invalid("Die Quellen oder die Kapitelreihenfolge stimmen nicht.")
        }
    }
}
