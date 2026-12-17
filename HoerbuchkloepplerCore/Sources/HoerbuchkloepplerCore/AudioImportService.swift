import Foundation
import AVFoundation
import Darwin
import os

/// Zähler für tatsächlich ausgeführte Analyseanforderungen. Ein gebündelter
/// AVFoundation-Aufruf lädt drei Eigenschaften; Artwork-Daten bleiben separat.
struct ImportAnalysisMetrics: Sendable, Codable {
    var sourceAnalyses = 0
    var assetLoadRequests = 0
    var artworkDataRequests = 0
    var trackLanguageRequests = 0
    var chapterProcessRequests = 0
}

/// Der Importdienst benutzt denselben Snapshot-Typ wie Staging und Projektformat.
typealias ImportSourceIdentity = FileSystemIdentity

extension FileSystemIdentity {
    /// Folgt Symlinks: Der Importdienst vergleicht den sichtbaren Pfad und die
    /// aufgelöste Lese-URL gegen dieselbe Zieldatei.
    init?(followingSymlink url: URL) {
        var info = stat()
        guard url.withUnsafeFileSystemRepresentation({ path in
            path.map { fstatat(AT_FDCWD, $0, &info, 0) } ?? -1
        }) == 0 else { return nil }
        self.init(stat: info)
    }
}

/// Unveränderlicher Metadaten-Snapshot: AVMetadataItem wird ausschließlich
/// gelesen. Große Bilddaten werden erst bei der tatsächlichen Coversuche geladen.
struct ImportedSourceAnalysis: @unchecked Sendable {
    let file: AudioFile
    let identity: ImportSourceIdentity
    let artworkItems: [AVMetadataItem]
    let bookMetadata: [String: String]

    func isCurrent() -> Bool {
        ImportSourceIdentity(followingSymlink: file.url)?.matchesContentSnapshot(identity) == true
            && ImportSourceIdentity(followingSymlink: file.sourceURL)?.matchesContentSnapshot(identity) == true
    }
}

enum SourceAnalysisResult: Sendable {
    case success(ImportedSourceAnalysis)
    case failure(AudioImportFailure)
    case cancelled
}

final class AudioImportService: Sendable {
    private struct State: Sendable {
        var configuredWorkers = 4
        var counters = ImportAnalysisMetrics()
        var artworkCache: [URL: ImportedSourceAnalysis] = [:]
    }

    private let state = OSAllocatedUnfairLock(initialState: State())

    /// Begrenzte Parallelität für lokale und langsamere externe Datenträger.
    /// Höhere Werte bleiben auch bei fehlerhaften Settings auf acht begrenzt.
    var workerLimit: Int {
        get { state.withLock { $0.configuredWorkers } }
        set { state.withLock { $0.configuredWorkers = min(8, max(1, newValue)) } }
    }
    var metrics: ImportAnalysisMetrics { state.withLock { $0.counters } }
    func recordChapterRequest() { state.withLock { $0.counters.chapterProcessRequests += 1 } }

    func analyze(_ file: FoundFile) async -> SourceAnalysisResult {
        guard !Task.isCancelled else { return .cancelled }
        state.withLock { $0.counters.sourceAnalyses += 1 }
        // Weichen sichtbarer und aufgelöster Pfad schon hier voneinander ab, ist
        // die Quelle zwischen Scan und Analyse getauscht worden. Die drei
        // späteren Prüfungen melden denselben Sachverhalt als `.sourceChanged`;
        // „Audioanalyse fehlgeschlagen" schickte den Nutzer in die falsche Ecke.
        guard let identity = ImportSourceIdentity(followingSymlink: file.readURL),
              ImportSourceIdentity(followingSymlink: file.source)?.matchesContentSnapshot(identity) == true else {
            return .failure(AudioImportFailure(sourceURL: file.source, reason: .sourceChanged))
        }
        let asset = AVURLAsset(url: file.readURL)
        return await withTaskCancellationHandler {
            do {
                guard !Task.isCancelled else { return .cancelled }
                state.withLock { $0.counters.assetLoadRequests += 1 }
                let (tracks, duration, metadata) = try await asset.load(.tracks, .duration, .metadata)
                guard !Task.isCancelled else { return .cancelled }
                guard ImportSourceIdentity(followingSymlink: file.readURL)?.matchesContentSnapshot(identity) == true,
                      ImportSourceIdentity(followingSymlink: file.source)?.matchesContentSnapshot(identity) == true else {
                    return .failure(AudioImportFailure(sourceURL: file.source, reason: .sourceChanged))
                }
                guard let audioTrack = tracks.first(where: { $0.mediaType == .audio }) else {
                    return .failure(AudioImportFailure(sourceURL: file.source, reason: .noAudioTrack))
                }
                let seconds = CMTimeGetSeconds(duration)
                guard seconds.isFinite, seconds > 0 else {
                    return .failure(AudioImportFailure(sourceURL: file.source, reason: .unreadableDuration))
                }
                if file.isChapterContainer {
                    let audioDuration = try await audioTrack.load(.timeRange).duration
                    if AACDurationCheck.hasLikelyOverflow(at: file.readURL,
                        reportedSeconds: CMTimeGetSeconds(audioDuration)) {
                        return .failure(AudioImportFailure(sourceURL: file.source, reason: .durationOverflow))
                    }
                }
                let title = await AudioFile.findRobustTag(for: "title", in: metadata)
                    ?? file.source.deletingPathExtension().lastPathComponent
                guard !Task.isCancelled else { return .cancelled }
                guard ImportSourceIdentity(followingSymlink: file.readURL)?.matchesContentSnapshot(identity) == true,
                      ImportSourceIdentity(followingSymlink: file.source)?.matchesContentSnapshot(identity) == true else {
                    return .failure(AudioImportFailure(sourceURL: file.source, reason: .sourceChanged))
                }
                var bookMetadata = await Self.bookMetadata(from: metadata)
                if bookMetadata["language"] == nil {
                    state.withLock { $0.counters.trackLanguageRequests += 1 }
                    if let (code, extended) = try? await audioTrack.load(.languageCode, .extendedLanguageTag),
                       let language = extended ?? code, !language.isEmpty, language != "und" {
                        bookMetadata["language"] = language
                    }
                }
                guard !Task.isCancelled else { return .cancelled }
                guard ImportSourceIdentity(followingSymlink: file.readURL)?.matchesContentSnapshot(identity) == true,
                      ImportSourceIdentity(followingSymlink: file.source)?.matchesContentSnapshot(identity) == true else {
                    return .failure(AudioImportFailure(sourceURL: file.source, reason: .sourceChanged))
                }
                var audio = AudioFile(foundFile: file, startTime: 0, duration: seconds, chapterTitle: title)
                if tracks.filter({ $0.mediaType == .audio }).count == 1 {
                    audio.sourceExtent = .init(duration: seconds, identity: identity)
                }
                let analysis = ImportedSourceAnalysis(
                    file: audio,
                    identity: identity,
                    artworkItems: metadata.filter(AudioFile.isArtworkItem),
                    bookMetadata: bookMetadata
                )
                state.withLock { $0.artworkCache[file.readURL] = analysis }
                return .success(analysis)
            } catch {
                if Task.isCancelled { return .cancelled }
                return .failure(AudioImportFailure(sourceURL: file.source, reason: .analysisFailed))
            }
        } onCancel: {
            asset.cancelLoading()
        }
    }

    /// Zusätzliche Buchfelder aus demselben AVFoundation-Snapshot. Die Keys
    /// entsprechen den Ausgabe-Tags und lassen sich ohne GUI-Abhängigkeit in
    /// ein Projekt übernehmen. Ein veränderter Quellpfad liefert keine alten Werte.
    func metadata(for url: URL) -> [String: String]? {
        guard let analysis = state.withLock({ $0.artworkCache[url] }), analysis.isCurrent() else { return nil }
        return analysis.bookMetadata
    }

    static func bookMetadata(from items: [AVMetadataItem]) async -> [String: String] {
        // Neben Klarnamen und MP4-Atomen auch die ID3-Frame-IDs von MP3-Quellen
        // (AVFoundation liefert dort `TCOM`/`TIT1`/`TPOS` als Key), damit
        // Sprecher, Reihe und Band je Container gleich gelesen werden.
        let aliases = [
            "narrator": "narrator", "narration": "narrator", "reader": "narrator",
            "composer": "narrator", "%a9wrt": "narrator", "©wrt": "narrator", "tcom": "narrator",
            "series": "series", "grouping": "series", "%a9grp": "series", "©grp": "series", "tit1": "series",
            "volume_number": "volume_number", "disc": "volume_number", "discnumber": "volume_number",
            "disk": "volume_number", "tpos": "volume_number",
            "series_part": "volume_number", "language": "language"
        ]
        var result: [String: String] = [:]
        for item in items {
            guard !Task.isCancelled else { return result }
            // Ganze Tag-Namen vergleichen: series_part ist eine Bandnummer und
            // darf nicht versehentlich zugleich als Reihenname gelesen werden.
            let names = [item.commonKey?.rawValue, item.key.map { String(describing: $0) }, item.identifier?.rawValue]
                .compactMap { $0?.lowercased().split(whereSeparator: { $0 == "/" || $0 == ":" }).last.map(String.init) }
            guard let key = names.compactMap({ aliases[$0] }).first, result[key] == nil else { continue }
            if let value = try? await item.load(.stringValue), !value.isEmpty {
                // Text-Bandnummern wie „2/5" (ID3 TPOS, Vorbis DISCNUMBER)
                // nennen hinter dem Schrägstrich die Gesamtzahl; nur der Band
                // selbst ist die Nummer.
                if key == "volume_number" {
                    let number = value.split(
                        separator: "/",
                        maxSplits: 1,
                        omittingEmptySubsequences: false
                    ).first ?? ""
                    let trimmed = number.trimmingCharacters(in: .whitespaces)
                    // Tags dürfen nullgepolstert sein, direkte Eingaben nicht.
                    // Nur eine gültige positive UInt16-Bandnummer übernehmen;
                    // ein kaputtes Tag darf die spätere Konvertierung nicht
                    // wegen einer ungültigen Nutzer-Eingabeform blockieren.
                    if let parsed = UInt16(trimmed), parsed > 0 {
                        result[key] = String(parsed)
                    }
                } else {
                    result[key] = value
                }
            } else if key == "volume_number", names.contains("disk"),
                      let data = try? await item.load(.dataValue), data.count >= 4 {
                // Das native MP4-disk-Atom speichert die Nummer als UInt16 in
                // Big Endian hinter zwei reservierten Bytes, nicht als Text.
                let number = Int(data[data.startIndex + 2]) * 256 + Int(data[data.startIndex + 3])
                if number > 0 { result[key] = String(number) }
            }
        }
        return result
    }

    func clearCachedArtwork() { state.withLock { $0.artworkCache.removeAll() } }

    func retainCachedArtwork(for urls: [URL]) {
        let retained = Set(urls)
        state.withLock { $0.artworkCache = $0.artworkCache.filter { retained.contains($0.key) } }
    }

    func artwork(at url: URL) async -> Data? {
        if let cached = state.withLock({ $0.artworkCache[url] }), cached.isCurrent() {
            return await artwork(from: cached)
        }
        // Ein veralteter Eintrag war schlechter als gar keiner: Er lieferte
        // dauerhaft `nil`, während ein Cache-Fehltreffer neu analysiert und ein
        // inzwischen vorhandenes Cover gefunden hätte.
        state.withLock { $0.artworkCache[url] = nil }
        guard case .success(let analysis) = await analyze(FoundFile(source: url, resolved: url)) else { return nil }
        return await artwork(from: analysis)
    }

    func artwork(from analysis: ImportedSourceAnalysis) async -> Data? {
        guard !Task.isCancelled, analysis.isCurrent() else { return nil }
        let data = await AudioFile.extractEmbeddedArtwork(
            from: analysis.file.url,
            candidateCount: analysis.artworkItems.count
        ) { [self] in state.withLock { $0.counters.artworkDataRequests += 1 } }
        guard !Task.isCancelled, analysis.isCurrent() else { return nil }
        return data
    }

    /// Höchstens `workerLimit` Aufgaben gleichzeitig. Das Ergebnis behält die
    /// Eingangsreihenfolge auch dann, wenn eine spätere Quelle zuerst fertig ist.
    func orderedMap<Input: Sendable, Output: Sendable>(
        _ inputs: [Input],
        shouldCancel: @escaping @Sendable () -> Bool,
        operation: @escaping @Sendable (Input) async -> Output
    ) async -> [Output]? {
        guard !shouldCancel(), !Task.isCancelled else { return nil }
        return await withTaskGroup(of: (Int, Output).self) { group in
            var next = 0
            var results = [Output?](repeating: nil, count: inputs.count)
            for _ in 0..<min(workerLimit, inputs.count) {
                let index = next
                group.addTask { (index, await operation(inputs[index])) }
                next += 1
            }
            while let (index, output) = await group.next() {
                if shouldCancel() || Task.isCancelled {
                    group.cancelAll()
                    return nil
                }
                results[index] = output
                if next < inputs.count {
                    let index = next
                    group.addTask { (index, await operation(inputs[index])) }
                    next += 1
                }
            }
            return results.compactMap { $0 }
        }
    }
}
