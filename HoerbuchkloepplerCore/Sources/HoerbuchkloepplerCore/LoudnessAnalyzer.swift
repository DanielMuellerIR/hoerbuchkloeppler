import Foundation

enum LoudnessAnalyzer {
    static func gain(
        for job: ConversionJob,
        encoder: SegmentEncoder,
        measure: (@Sendable () throws -> LoudnessMeasurement)?
    ) -> Double? {
        guard job.settings.analyzeLoudness || job.settings.normalizeLoudness else { return 0 }

        let session = encoder.session
        let context = encoder.context
        do {
            let measurement = try measure?() ?? measureBook(plan: job.plan, encoder: encoder)
            let gain = job.settings.normalizeLoudness ? measurement.gainDB : 0
            let gainDescription = job.settings.normalizeLoudness
                ? L10n.text(". Gain across the book: \(String(gain)) dB")
                : L10n.text(". Analysis only, no level adjustment")
            session.enqueueLog(measurement.description + gainDescription, type: .info, runID: context.id)
            return context.isCancelled ? nil : gain
        } catch {
            guard !context.isCancelled else { return nil }
            if job.settings.normalizeLoudness {
                session.enqueueLog(
                    L10n.text("Loudness analysis failed: \(error.localizedDescription)"),
                    type: .highlight,
                    runID: context.id
                )
                return nil
            }

            // Der Dekodierpass kann den Start weiterer Prozesse gesperrt haben.
            // Nach reiner Informationsanalyse darf die Kodierung trotzdem starten.
            context.clearSegmentFailure()
            session.enqueueLog(
                L10n.text("Loudness analysis failed. Continuing conversion without a measurement: \(error.localizedDescription)"),
                type: .highlight,
                runID: context.id
            )
            return 0
        }
    }

    private static func measureBook(plan: ConversionPlan, encoder: SegmentEncoder) throws -> LoudnessMeasurement {
        let session = encoder.session
        let context = encoder.context
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("HB_Temp_\(UUID().uuidString)")
        try OwnedTemporaryDirectory.create(directory)
        context.registerTempDirectory(directory)
        defer { context.removeTempDirectory(directory) }

        let files = plan.groups.flatMap { $0 }
        let input: FFmpegMuxer.Input
        let format: String
        if let source = plan.directSource {
            try ConversionPlanner.validateInputSnapshots(for: files, expected: plan.inputSnapshots)
            input = .source(source)
            let channels = encoder.settings.isMono ? "mono" : "stereo"
            format = "aformat=sample_rates=\(encoder.settings.sampleRate):channel_layouts=\(channels),"
        } else {
            guard let segments = encoder.encode(
                files, in: directory, mode: .decodeWAV,
                progress: EncodingProgress(base: 0, weight: 0)
            ) else { throw LoudnessError.bookDecodingFailed }
            input = .segments(segments)
            format = ""
        }
        session.enqueueLog(L10n.text("Loudness analysis requires an additional pass over the entire audiobook."),
                           type: .info, runID: context.id)
        session.enqueueSegmentReset(title: L10n.text("Measuring audiobook loudness"), phase: .measuringLoudness, runID: context.id)
        let process = Process()
        process.executableURL = encoder.executableURL
        process.arguments = ["-nostdin", "-hide_banner", "-nostats"] + (try input.arguments(in: directory)) + [
            "-map", "0:a:0", "-af", format + "loudnorm=I=-18:TP=-1:LRA=50:print_format=json", "-f", "null", "-"
        ]
        let pipe = Pipe()
        process.standardError = pipe
        process.standardOutput = FileHandle.nullDevice
        let reader = ProcessPipeReader(handle: pipe.fileHandleForReading)
        guard try context.run(process) else { throw CancellationError() }
        defer { context.unregister(process) }
        try? pipe.fileHandleForWriting.close()
        reader.start()
        process.waitUntilExit()
        let background = ProcessTerminator.terminateRemainingOwnedGroup(process)
        let data = reader.waitUntilEOF(timeout: 0.25)
        if context.isCancelled { throw CancellationError() }
        guard !reader.joinTimedOut, !reader.failedToReadOutput else {
            throw LoudnessError.incompleteToolOutput
        }
        guard process.terminationStatus == 0, !background else {
            throw LoudnessError.analysisFailed(diagnostic: String(decoding: data, as: UTF8.self))
        }
        try ConversionPlanner.validateInputSnapshots(for: files, expected: plan.inputSnapshots)
        return try LoudnessMeasurement.parse(data)
    }
}

// Die reine Pegelberechnung lässt sich auch ohne das macOS-Ressourcenbundle testen.
extension LoudnessError: LocalizedError {
    var errorDescription: String? {
        switch self {
        case .noFiniteMeasurement:
            L10n.text("Couldn’t measure a finite loudness value. The audio may be silent or too short.")
        case .bookDecodingFailed:
            L10n.text("Audiobook decoding failed or was canceled.")
        case .analysisFailed(let diagnostic):
            L10n.text("ffmpeg loudness analysis failed: \(diagnostic)")
        case .incompleteToolOutput:
            L10n.text("ffmpeg loudness analysis returned incomplete output.")
        }
    }
}

extension LoudnessMeasurement {
    var description: String { L10n.text("Audiobook loudness: \(String(integratedLUFS)) LUFS, true peak: \(String(truePeakDB)) dBTP") }
}
