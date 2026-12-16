import Foundation
import Darwin

// Ausgabeplanung und Snapshot-Prüfung, gemeinsam für CLI und GUI.
public struct ConversionPlan: Sendable {
    public let groups: [[AudioFile]]
    public let outputURLs: [URL]
    let outputSnapshots: [OutputDestinationSnapshot]
    let outputDirectorySnapshots: [OutputDestinationSnapshot]
    let inputSnapshots: [String: OutputDestinationSnapshot]

    /// Der letzte Abschnitt muss genau bis zum analysierten Dateiende reichen.
    /// Bei einer gekürzten Auswahl, einem Split oder einem geänderten Snapshot
    /// wäre der unbeschränkte Lesezugriff sonst länger als die geplante Ausgabe.
    var directSource: URL? {
        guard groups.count == 1, let files = groups.first, let first = files.first,
              let extent = first.sourceExtent, inputSnapshots.count == 1,
              case .existing(let planned) = inputSnapshots.values.first,
              extent.identity.matchesContentSnapshot(planned) else { return nil }
        var end = 0.0
        for file in files {
            guard file.url == first.url, file.sourceURL == first.sourceURL,
                  file.sourceExtent == extent, file.duration > 0,
                  abs(file.startTime - end) < 1e-8 else { return nil }
            end = file.startTime + file.duration
        }
        return abs(end - extent.duration) < 1e-8 ? first.url : nil
    }

    /// Prüft jede tatsächliche Ausgabe. Ein einzelnes überlanges Kapitel
    /// lässt sich auch bei aktivem Split nicht an einer Kapitelgrenze teilen.
    public func durationWarnings(sampleRate: Int) -> [String] {
        guard sampleRate > 0 else { return [] }
        let limit = AACDurationCheck.wrapFrames / Double(sampleRate)
        return zip(groups, outputURLs).compactMap { group, output in
            guard group.reduce(0.0, { $0 + $1.duration }) >= limit else { return nil }
            let hours = String(format: "%.2f", locale: Locale(identifier: "de_DE"), limit / 3600)
            return "\(output.lastPathComponent) erreicht die 32-Bit-Grenze der MP4-Dauer "
                + "(\(hours) Stunden bei \(sampleRate) Hz). Ältere Player können die Dauer falsch lesen. "
                + "Bitte die maximale Ausgabedauer verkürzen und überlange Einzelkapitel teilen."
        }
    }

    /// Ziele, deren Verzeichniseintrag bei der Planung bereits existierte.
    /// Anders als `FileManager.fileExists` folgt diese Auskunft Symlinks nicht;
    /// deshalb verlangt auch ein gebrochener Ziel-Symlink eine Bestätigung.
    public var outputURLsRequiringOverwriteConfirmation: [URL] {
        zip(outputURLs, outputSnapshots).compactMap { url, snapshot in
            if case .missing = snapshot { return nil }
            return url
        }
    }
}

enum ConversionPlanner {
    static func makePlan(files: [AudioFile], outputURL: URL, maxDurationHours: Int?) -> ConversionPlan {
        let groups = splitAudioFilesIfNeeded(files, maxDurationHours: maxDurationHours)
        let outputs = groups.indices.map {
            resolveOutputURL(outputURL, groupIndex: $0, splitGroupsCount: groups.count)
        }
        let inputSnapshots = Dictionary(
            files.map {
                let key = FileSystemEntry.canonicalPath($0.url)
                return (key, FileSystemEntry.snapshot(of: $0.url, followSymlink: true))
            },
            uniquingKeysWith: { first, _ in first }
        )
        return ConversionPlan(
            groups: groups,
            outputURLs: outputs,
            outputSnapshots: outputs.map { FileSystemEntry.snapshot(of: $0) },
            outputDirectorySnapshots: outputs.map {
                FileSystemEntry.snapshot(
                    of: $0.deletingLastPathComponent(),
                    followSymlink: true
                )
            },
            inputSnapshots: inputSnapshots
        )
    }

    /// Der Zielname allein reicht bei einer anfangs fehlenden Ausgabedatei
    /// nicht: Ein Dateisynchronisierer kann den Elternordner zwischen Planung
    /// und Konvertierung austauschen. Verzeichnisgröße und Zeitstempel ändern
    /// sich regulär; Volume und Inode binden dagegen den ausgewählten Ordner.
    static func validateOutputDirectorySnapshot(
        for output: URL,
        expected: OutputDestinationSnapshot
    ) throws {
        let directory = output.deletingLastPathComponent()
        let current = FileSystemEntry.snapshot(of: directory, followSymlink: true)
        switch (expected, current) {
        case (.existing(let old), .existing(let new))
            where old.matchesDirectoryEntry(new):
            return
        case (_, .inaccessible(let number)):
            throw ConversionOutputError.destinationDirectoryInaccessible(
                directory,
                number
            )
        case (.inaccessible(let number), _):
            throw ConversionOutputError.destinationDirectoryInaccessible(
                directory,
                number
            )
        default:
            throw ConversionOutputError.destinationDirectoryChanged(directory)
        }
    }

    static func validateInputSnapshots(
        for files: [AudioFile],
        expected: [String: OutputDestinationSnapshot]
    ) throws {
        var checked = Set<String>()
        for file in files {
            let key = FileSystemEntry.canonicalPath(file.url)
            guard checked.insert(key).inserted else { continue }
            let current = FileSystemEntry.snapshot(of: file.url, followSymlink: true)
            guard let planned = expected[key] else {
                throw ConversionOutputError.sourceChanged(file.sourceURL)
            }
            switch (planned, current) {
            case (.existing(let old), .existing(let new))
                where old.matchesContentSnapshot(new):
                continue
            case (_, .inaccessible(let number)):
                throw ConversionOutputError.sourceInaccessible(file.sourceURL, number)
            default:
                throw ConversionOutputError.sourceChanged(file.sourceURL)
            }
        }
    }

    static func validateConversionPlan(_ plan: ConversionPlan) throws {
        // Ohne Eingabedateien ist nichts am Ziel verändert — es gibt schlicht
        // nichts zu konvertieren. Der frühere Sammelfehler meldete stattdessen
        // „Die Zieldatei wurde seit der Bestätigung verändert: /".
        guard !plan.groups.isEmpty,
              plan.groups.allSatisfy({ !$0.isEmpty }) else {
            throw ConversionOutputError.noInputFiles
        }
        guard plan.groups.count == plan.outputURLs.count,
              plan.outputURLs.count == plan.outputSnapshots.count,
              plan.outputURLs.count == plan.outputDirectorySnapshots.count else {
            throw ConversionOutputError.destinationChanged(
                plan.outputURLs.first ?? URL(fileURLWithPath: "/")
            )
        }
        let files = plan.groups.flatMap { $0 }
        for group in plan.groups {
            var timeline = FFMetadata.Timeline()
            for file in group {
                _ = try timeline.append(file)
            }
        }
        try validateInputSnapshots(for: files, expected: plan.inputSnapshots)

        let inputByPath = Dictionary(
            files.map { (FileSystemEntry.canonicalPath($0.url), $0) },
            uniquingKeysWith: { first, _ in first }
        )
        let inputIdentities: [(AudioFile, FileSystemIdentity)] = files.compactMap { file in
            guard case .existing(let identity) = plan.inputSnapshots[FileSystemEntry.canonicalPath(file.url)] else {
                return nil
            }
            return (file, identity)
        }
        var seenOutputs = Set<String>()

        for (index, output) in plan.outputURLs.enumerated() {
            try validateOutputDirectorySnapshot(
                for: output,
                expected: plan.outputDirectorySnapshots[index]
            )
            let outputPath = FileSystemEntry.canonicalPath(output)
            guard seenOutputs.insert(outputPath).inserted else {
                throw ConversionOutputError.destinationChanged(output)
            }
            let planned = plan.outputSnapshots[index]
            let current = FileSystemEntry.snapshot(of: output)
            guard planned.matchesContent(of: current) else {
                if case .inaccessible(let number) = current {
                    throw ConversionOutputError.destinationInaccessible(output, number)
                }
                throw ConversionOutputError.destinationChanged(output)
            }
            if case .inaccessible(let number) = planned {
                throw ConversionOutputError.destinationInaccessible(output, number)
            }
            if case .existing(let identity) = planned,
               identity.mode & mode_t(S_IFMT) == mode_t(S_IFDIR) {
                throw ConversionOutputError.destinationIsDirectory(output)
            }
            if let input = inputByPath[outputPath] {
                throw ConversionOutputError.destinationAliasesInput(output, input.sourceURL)
            }
            if let outputIdentity = FileSystemEntry.identity(at: output, followSymlink: true),
               let match = inputIdentities.first(where: {
                   $0.1.device == outputIdentity.device && $0.1.inode == outputIdentity.inode
               }) {
                throw ConversionOutputError.destinationAliasesInput(output, match.0.sourceURL)
            }
        }
    }

    static func resolveOutputURL(_ url: URL, groupIndex: Int, splitGroupsCount: Int) -> URL {
        if splitGroupsCount <= 1 { return url }
        let baseName = url.deletingPathExtension().lastPathComponent
        let fileExt = url.pathExtension
        let parentDir = url.deletingLastPathComponent()
        return parentDir.appendingPathComponent("\(baseName)-\(String(format: "%02d", groupIndex + 1))").appendingPathExtension(fileExt)
    }

    static func splitAudioFilesIfNeeded(_ files: [AudioFile], maxDurationHours: Int?) -> [[AudioFile]] {
        // Eine leere Eingabe ergibt eine leere Gruppenliste — sonst hätte
        // derselbe Aufruf je nach Einstellung zwei Formen (`[]` gegen `[[]]`)
        // und der leere Plan liefe in einen sachfremden Zielfehler.
        guard !files.isEmpty else { return [] }
        guard let maxHours = maxDurationHours, maxHours > 0 else { return [files] }
        let limit = Double(maxHours) * 3600
        var result: [[AudioFile]] = []
        var currentGroup: [AudioFile] = []
        var currentDuration: TimeInterval = 0
        for file in files {
            if !currentGroup.isEmpty, currentDuration + file.duration > limit {
                result.append(currentGroup)
                currentGroup = []
                currentDuration = 0
            }
            currentGroup.append(file)
            currentDuration += file.duration
        }
        result.append(currentGroup)
        return result
    }
}
