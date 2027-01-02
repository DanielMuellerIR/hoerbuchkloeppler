import Foundation

public struct TagCandidate: Identifiable, Equatable, Sendable {
    public let id = UUID()
    public let type: String
    public let key: String
    public let value: String
    public init(type: String, key: String, value: String) { self.type = type; self.key = key; self.value = value }
}

struct MetadataResolution: Equatable, Sendable {
    let title: String
    let author: String
    let shouldShowSelection: Bool
}

enum MediaInfoService {
    /// Stellt für `mediainfo` eine UTF-8-Zeichenkodierung sicher, auch wenn die
    /// GUI-App ohne Shell-Locale gestartet wird oder von außen `LC_ALL=C` bzw.
    /// ungültige `LANG`/`LC_*`-Werte erbt. `mediainfo` ruft `setlocale(LC_ALL, "")`
    /// auf und fällt schon bei einer einzelnen ungültigen Kategorie komplett auf
    /// die C-Locale (Latin-1) zurück. `LC_ALL=en_US.UTF-8` existiert auf macOS
    /// zuverlässig (inkl. Deployment Target 13.0) und überstimmt nach POSIX alle
    /// übrigen Locale-Variablen gezielt nur für diesen Kindprozess.
    static func utf8Environment(
        base: [String: String] = ProcessInfo.processInfo.environment
    ) -> [String: String] {
        var environment = base
        environment["LC_ALL"] = "en_US.UTF-8"
        return environment
    }

    enum TextOutcome: Equatable {
        case output(String)
        case empty
        case decodingFailed
        case cancelled
        case timedOut
        case exitStatus(Int32)
        case failed(String)
    }

    static func queryText(
        for fileURL: URL,
        executableURL: URL,
        context: ToolProcessContext
    ) -> TextOutcome {
        switch ProcessRunner.capture(
            executableURL: executableURL,
            arguments: [fileURL.path],
            environment: utf8Environment(),
            context: context,
            timeout: 10
        ) {
        case .completed(let status, let data) where status == 0:
            guard !data.isEmpty else { return .empty }
            guard let text = decodeText(from: data) else { return .decodingFailed }
            return .output(text)
        case .timedOut:
            return .timedOut
        case .cancelled:
            return .cancelled
        case .completed(let status, _):
            return .exitStatus(status)
        case .failed(let reason):
            return .failed(reason)
        }
    }

    static func readText(
        for fileURL: URL,
        executableURL: URL?,
        context: ToolProcessContext
    ) -> String {
        guard let executableURL else {
            return L10n.text("MediaInfo was not found on this system.")
        }
        switch queryText(for: fileURL, executableURL: executableURL, context: context) {
        case .output(let text):
            return text
        case .empty:
            return L10n.text("MediaInfo returned no information.")
        case .decodingFailed:
            return L10n.text("Decoding failed.")
        case .timedOut:
            return L10n.text("MediaInfo timed out after 10 seconds.")
        case .cancelled:
            return L10n.text("The MediaInfo query was canceled.")
        case .exitStatus(let status):
            return L10n.text("MediaInfo ended with exit code \(String(status)).")
        case .failed(let reason):
            return L10n.text("Error: \(reason)")
        }
    }

    static func decodeText(from data: Data) -> String? {
        encodings(for: data, probeUnmarkedUTF16: false).lazy
            .compactMap { String(data: data, encoding: $0) }.first
    }

    static func readTitleAndAuthor(
        for file: URL,
        executableURL: URL? = nil,
        context: ToolProcessContext?
    ) -> (titles: [TagCandidate], authors: [TagCandidate])? {
        guard context?.isCancelled != true,
              let executable = executableURL ?? ToolLocator.binaryURL(name: "mediainfo") else { return nil }
        let result = ProcessRunner.capture(
            executableURL: executable,
            arguments: ["--Output=JSON", file.path],
            environment: utf8Environment(),
            context: context,
            timeout: 10
        )
        guard case .completed(let status, let data) = result, status == 0,
              context?.isCancelled != true,
              let general = decodeGeneralTrack(from: data) else { return nil }
        return metadataCandidates(from: general)
    }

    static func decodeGeneralTrack(from data: Data) -> [String: Any]? {
        // Pro Zeichensatz erst den JSON-Parse prüfen. Latin-1 kann fast jede
        // Bytefolge als Text darstellen und darf einen später tatsächlich
        // passenden UTF-16-Versuch nicht vorzeitig verdrängen.
        for encoding in encodings(for: data, probeUnmarkedUTF16: true) {
            guard let text = String(data: data, encoding: encoding),
                  let start = text.firstIndex(of: "{"),
                  let end = text.lastIndex(of: "}"),
                  start <= end,
                  let jsonData = String(text[start...end]).data(using: .utf8),
                  let object = try? JSONSerialization.jsonObject(with: jsonData),
                  let root = object as? [String: Any],
                  let media = root["media"] as? [String: Any],
                  let tracks = media["track"] as? [[String: Any]],
                  let general = tracks.first(where: { $0["@type"] as? String == "General" }) else {
                continue
            }
            return general
        }
        return nil
    }

    private static func metadataCandidates(
        from general: [String: Any]
    ) -> (titles: [TagCandidate], authors: [TagCandidate]) {
        func value(for key: String) -> String? {
            general[key] as? String ?? (general[key] as? [String])?.first
        }
        var titles: [TagCandidate] = []
        var authors: [TagCandidate] = []
        if let album = value(for: "Album") {
            titles.append(TagCandidate(type: "MediaInfo", key: "Album", value: album))
        }
        if let title = value(for: "Title") {
            titles.append(TagCandidate(type: "MediaInfo", key: "Title", value: title))
        }
        if let performer = value(for: "Performer") {
            authors.append(TagCandidate(type: "MediaInfo", key: "Performer", value: performer))
        }
        if let albumPerformer = value(for: "Album_Performer") {
            authors.append(TagCandidate(type: "MediaInfo", key: "Album_Performer", value: albumPerformer))
        }
        return (titles, authors)
    }

    /// `allowsSelectionUI: false` ist der headless-Pfad (CLI): Bei mehrdeutigen
    /// Kandidaten gewinnt der erste in Listenreihenfolge — also Album vor Title
    /// bzw. Performer vor Album_Performer (siehe `metadataCandidates`) — statt
    /// den Wert leer zu lassen. In der GUI führt Mehrdeutigkeit zur manuellen Auswahl.
    static func resolveMetadata(
        currentTitle: String,
        currentAuthor: String,
        titleCandidates: [TagCandidate],
        authorCandidates: [TagCandidate],
        allowsSelectionUI: Bool = true
    ) -> MetadataResolution {
        func resolve(current: String, candidates: [TagCandidate]) -> (String, Bool) {
            guard current.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                return (current, false)
            }
            let values = candidates
                .map { $0.value.trimmingCharacters(in: .whitespacesAndNewlines) }
                .filter { !$0.isEmpty }
            let uniqueValues = Array(Set(values)).sorted()
            if uniqueValues.count == 1 { return (uniqueValues[0], false) }
            guard allowsSelectionUI else {
                // Headless: erster nichtleerer Kandidat oder unverändert leer.
                return (values.first ?? current, false)
            }
            return (current, true)
        }

        let resolvedTitle = resolve(current: currentTitle, candidates: titleCandidates)
        let resolvedAuthor = resolve(current: currentAuthor, candidates: authorCandidates)
        return MetadataResolution(
            title: resolvedTitle.0,
            author: resolvedAuthor.0,
            shouldShowSelection: resolvedTitle.1 || resolvedAuthor.1
        )
    }

    private static func encodings(for data: Data, probeUnmarkedUTF16: Bool) -> [String.Encoding] {
        if data.starts(with: [0xFF, 0xFE]) || data.starts(with: [0xFE, 0xFF]) {
            return [.utf16, .utf8, .isoLatin1]
        }
        // Nur JSON kann anhand seiner Struktur bestätigen, dass eine unmarkierte
        // Bytefolge tatsächlich UTF-16 ist. Als 8-Bit-Rückfall dient ISO-8859-1
        // statt MacRoman, weil `mediainfo` ohne UTF-8-Locale Latin-1 ausgibt.
        return probeUnmarkedUTF16 ? [.utf8, .utf16, .isoLatin1] : [.utf8, .isoLatin1]
    }
}
