import ArgumentParser
import HoerbuchkloepplerCore

enum CLIOutputFormat: String, ExpressibleByArgument, Sendable {
    case text
    case json
}

enum CLIEncodingMode: String, ExpressibleByArgument, Sendable {
    case parallel
    case standard

    init?(argument: String) {
        self.init(rawValue: argument.lowercased())
    }
}

/// Hält einen ungültigen Eingabewert bis zur Validierung fest. So kann
/// ArgumentParser weiterhin Hilfe anzeigen, bevor es die Optionen prüft.
enum CLIOption<Value: ExpressibleByArgument & Sendable>: ExpressibleByArgument, Sendable {
    case accepted(Value)
    case invalid(String)

    init(argument: String) {
        if let value = Value(argument: argument) { self = .accepted(value) }
        else { self = .invalid(argument) }
    }

    var defaultValueDescription: String {
        switch self {
        case .accepted(let value): return value.defaultValueDescription
        case .invalid(let argument): return argument
        }
    }

    func validated(_ message: (String) -> String) throws -> Value {
        switch self {
        case .accepted(let value): return value
        case .invalid(let argument): throw ValidationError(message(argument))
        }
    }
}

/// Sendable-Snapshot der von ArgumentParser gefüllten Optionen. Die Parser-
/// Konformität bleibt dadurch nichtisoliert; nur die eigentliche Ausführung
/// wechselt anschließend auf den Main Actor.
struct CLIOptions: Sendable {
    let folderPath: String
    let project: String?
    let files: [String]
    let inspect: Bool
    let format: CLIOutputFormat
    let mode: CLIEncodingMode?
    let bitrate: String?
    let samplerate: Int?
    let maxDuration: Int?
    let title: String?
    let author: String?
    let genre: String?
    let cover: String?
    let noCover: Bool
    let mono: Bool
    let stereo: Bool
    let output: String?
    let verbose: Bool
    let force: Bool
    let workers: Int?
    let importWorkers: Int?
    let analyzeLoudness: Bool
    let normalizeLoudness: Bool
    let narrator: String?
    let series: String?
    let volumeNumber: String?
    let language: String?
}

@main
struct KloepplerCLI: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "kloeppler",
        abstract: L10n.text("Create M4B audiobooks from audio files.")
    )

    @Argument(help: ArgumentHelp(L10n.text("Absolute path to the folder containing the audio files.")))
    var folderPath: String?

    @Option(name: .long, help: ArgumentHelp(L10n.text("Open a versioned .hkproject with a custom chapter order.")))
    var project: String?

    @Option(name: .customLong("file"), parsing: .singleValue, help: ArgumentHelp(L10n.text("Add an audio file in the specified order. Repeat for each file.")))
    var files: [String] = []

    @Flag(name: .long, help: ArgumentHelp(L10n.text("Analyze sources and preview the output plan without creating files.")))
    var inspect = false

    @Option(name: .long, help: ArgumentHelp(L10n.text("Output format: text or json. In JSON mode, conversions emit versioned events.")))
    var format: CLIOption<CLIOutputFormat> = .accepted(.text)

    @Option(name: .shortAndLong, help: ArgumentHelp(L10n.text("Encoding mode: 'parallel' for performance or 'standard' for sequential encoding.")))
    var mode: CLIOption<CLIEncodingMode>?

    @Option(name: .long, help: ArgumentHelp(L10n.text("Target bitrate, such as '48k' or '64k'.")))
    var bitrate: String?

    @Option(name: .long, help: ArgumentHelp(L10n.text("Sample rate in Hz, such as 48000.")))
    var samplerate: Int?

    @Option(name: .long, help: ArgumentHelp(L10n.text("Maximum hours per output file. Longer books are split into numbered parts (-01, -02, …). Use 0 for no limit.")))
    var maxDuration: Int?

    @Option(name: .long, help: ArgumentHelp(L10n.text("Override the book title from the tags. Also used for the output filename.")))
    var title: String?

    @Option(name: .long, help: ArgumentHelp(L10n.text("Override the author from the tags, for example to remove translator credits.")))
    var author: String?

    @Option(name: .long, help: ArgumentHelp(L10n.text("Set the genre.")))
    var genre: String?

    @Option(name: .long, help: ArgumentHelp(L10n.text("Use the specified image file as the cover.")))
    var cover: String?

    @Flag(name: .long, help: ArgumentHelp(L10n.text("Create the audiobook without a cover, even if the source contains one.")))
    var noCover: Bool = false

    @Flag(name: .long, help: ArgumentHelp(L10n.text("Encode in mono.")))
    var mono: Bool = false

    @Flag(name: .long, help: ArgumentHelp(L10n.text("Encode in stereo.")))
    var stereo: Bool = false

    @Option(name: [.short, .long], help: ArgumentHelp(L10n.text("Output folder (creates <Title>.m4b) or full .m4b path. Defaults to the parent folder of the source. Specify --output if the source volume is full or read-only.")))
    var output: String?

    @Flag(name: .shortAndLong, help: ArgumentHelp(L10n.text("Log all paths and operations in detail.")))
    var verbose: Bool = false

    @Flag(name: .shortAndLong, help: ArgumentHelp(L10n.text("Overwrite output files without asking.")))
    var force: Bool = false

    @Option(name: .long, help: ArgumentHelp(L10n.text("Maximum concurrent encoding processes (1–32). Automatic mode uses up to four.")))
    var workers: Int?
    @Option(name: .long, help: ArgumentHelp(L10n.text("Concurrent source analyses (1–8, default 4).")))
    var importWorkers: Int?

    @Flag(name: .long, help: ArgumentHelp(L10n.text("Measure audiobook loudness in an extra pass. Direct encoding skips temporary WAV files.")))
    var analyzeLoudness = false
    @Flag(name: .long, help: ArgumentHelp(L10n.text("Normalize the entire book to -18 LUFS, subject to peak headroom. Includes loudness analysis.")))
    var normalizeLoudness = false
    @Option(name: .long, help: ArgumentHelp(L10n.text("Narrator, stored as the MP4 composer.")))
    var narrator: String?
    @Option(name: .long, help: ArgumentHelp(L10n.text("Audiobook series, stored as the MP4 grouping.")))
    var series: String?
    @Option(name: .long, help: ArgumentHelp(L10n.text("Volume number (1–65535).")))
    var volumeNumber: String?
    @Option(name: .long, help: ArgumentHelp(L10n.text("Audio language as an ISO 639 code, such as eng or deu.")))
    var language: String?

    private var validatedFormat: CLIOutputFormat {
        get throws {
            try format.validated { _ in L10n.text("--format expects text or json.") }
        }
    }

    private var validatedMode: CLIEncodingMode? {
        get throws {
            try mode?.validated { L10n.text("Invalid --mode '\($0)'. Choose 'parallel' or 'standard'.") }
        }
    }

    func validate() throws {
        if let importWorkers, !(1...8).contains(importWorkers) { throw ValidationError(L10n.text("--import-workers expects a value from 1 to 8.")) }
        // ArgumentParser meldet auch ungültige Projekt-Metadaten als Usage-Fehler.
        if let language {
            do { _ = try BookMetadata.outputLanguage(language) }
            catch { throw ValidationError(error.localizedDescription) }
        }
        if let volumeNumber {
            do { try BookMetadata.validateVolumeNumber(volumeNumber) }
            catch { throw ValidationError(error.localizedDescription) }
        }
        _ = try validatedFormat
        guard (folderPath != nil ? 1 : 0) + (project != nil ? 1 : 0) + (!files.isEmpty ? 1 : 0) == 1 else {
            throw ValidationError(L10n.text("Specify exactly one folder, one --project, or a sequence of --file options."))
        }
        if let workers, !(1...32).contains(workers) { throw ValidationError(L10n.text("--workers expects a value from 1 to 32.")) }
        _ = try validatedMode
        if let bitrate = bitrate, !AudioSettings.isValidBitrate(bitrate) {
            throw ValidationError(L10n.text("Invalid --bitrate '\(bitrate)'. Use 8 to 320 kbit/s, such as '48k' or '64000'."))
        }
        if let samplerate = samplerate, !(8000...48000).contains(samplerate) {
            throw ValidationError(L10n.text("Invalid --samplerate \(String(samplerate)). Use 8000–48000 Hz, such as 32000, 44100, or 48000."))
        }
        if let maxDuration, maxDuration < 0 {
            throw ValidationError(L10n.text("Invalid --max-duration \(String(maxDuration)). Use 0 for no limit or a positive number of hours."))
        }
        if mono && stereo {
            throw ValidationError(L10n.text("--mono and --stereo cannot be used together."))
        }
        if cover != nil && noCover {
            throw ValidationError(L10n.text("--cover and --no-cover cannot be used together."))
        }
    }

    mutating func run() async throws {
        let options = CLIOptions(
            folderPath: folderPath ?? "",
            project: project, files: files, inspect: inspect, format: try validatedFormat,
            mode: try validatedMode,
            bitrate: bitrate,
            samplerate: samplerate,
            maxDuration: maxDuration,
            title: title,
            author: author,
            genre: genre,
            cover: cover,
            noCover: noCover,
            mono: mono,
            stereo: stereo,
            output: output,
            verbose: verbose,
            force: force,
            workers: workers, importWorkers: importWorkers, analyzeLoudness: analyzeLoudness, normalizeLoudness: normalizeLoudness,
            narrator: narrator, series: series, volumeNumber: volumeNumber, language: language
        )
        try await CLIExecution(options: options).run()
    }
}
