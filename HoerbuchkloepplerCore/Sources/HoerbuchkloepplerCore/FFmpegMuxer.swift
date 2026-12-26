import Foundation

enum FFmpegMuxer {
    enum Input {
        case source(URL)
        case segments([URL])

        func arguments(in directory: URL) throws -> [String] {
            switch self {
            case .source(let url): return ["-i", url.path]
            case .segments(let segments):
                let list = directory.appendingPathComponent("audio_list.txt")
                try FFmpegWrapper.writeConcatList(segments, to: list)
                return ["-f", "concat", "-safe", "0", "-i", list.path]
            }
        }
    }

    /// Ein gemeinsamer Mux für direkte Quellen, WAV- und AAC-Segmente.
    private static func finalMuxArguments(
        inputArguments: [String],
        metaFile: URL,
        coverInput: String?,
        audioMode: MuxAudioMode,
        job: ConversionJob
    ) -> [String] {
        var arguments = ["-nostdin", "-y"] + inputArguments + ["-i", metaFile.path]
        // Parallelmodus: Die fertig kodierten Segmente werden per concat nur
        // noch kopiert (`-c:a copy`). Ohne `-copyts` setzt ffmpeg die Zeitstempel
        // je Segment neu auf und die Kapitelmarken aus der FFMETADATA-Datei
        // verschieben sich gegen den Ton. Abnahme der Kapitelstarts beider Modi:
        // tests/verify_audio_transitions.py.
        arguments += audioMode.timestampArguments
        if let coverInput { arguments += ["-i", coverInput] }
        arguments += audioMode.codecArguments
        arguments += [
            // Auch bei eingebetteten Kapiteln gelten die Titel des Projekts.
            "-map", "0:a:0", "-map_metadata", "1", "-map_chapters", "1",
            "-metadata", "title=\(job.title)",
            "-metadata", "album=\(job.title)",
            "-metadata", "artist=\(job.author)",
            "-metadata", "genre=\(job.genre)",
            "-metadata", "composer=\(job.narrator)",
            "-metadata", "grouping=\(job.series)",
            "-metadata", "disc=\(job.volumeNumber)",
            "-metadata", "language=\(job.language)",
            "-metadata:s:a:0", "language=\(job.language)"
        ]
        if coverInput != nil {
            arguments += ["-map", "2:0", "-c:v", "copy", "-disposition:v", "attached_pic"]
        }
        return arguments
    }

    // +faststart öffnet die Datei nochmals zum Lesen. Unter macOS teilt
    // /dev/fd/0 dann den Schreiboffset und ffmpeg kann Audiodaten überschreiben.
    // Stattdessen vor mdat Platz für moov lassen: vier Byte je AAC-Paket
    // (stsz), Kapitel- und Chunk-Tabellen, Tags, Cover und etwas Spielraum.
    private static func headerSize(job: ConversionJob, group: [AudioFile], duration: Double) -> Int {
        let packets = ceil(duration * Double(job.settings.sampleRate) / 1024)
        let tags = [job.title, job.title, job.author, job.genre, job.narrator, job.series,
                    job.volumeNumber, job.language]
        let bytes = 16_384 + Double(job.coverData?.count ?? 0)
            + tags.reduce(0.0) { $0 + Double($1.utf8.count) }
            + group.reduce(0.0) { $0 + 256 + Double($1.chapterTitle.utf8.count) }
            + 4 * packets
        return Int(min(Double(Int32.max), max(0, bytes)))
    }

    static func mux(
        _ input: Input,
        group: [AudioFile],
        directory: URL,
        staging: StagingOutputHandle,
        job: ConversionJob,
        session: ConversionSession,
        context: ConversionContext,
        executableURL: URL,
        audioMode: MuxAudioMode,
        progress: EncodingProgress,
        duration: TimeInterval
    ) -> Bool {
        let metaFile = directory.appendingPathComponent("chapters.txt")
        let inputArguments: [String]
        do {
            inputArguments = try input.arguments(in: directory)
            try FFMetadata.encodeChapters(group: group).write(to: metaFile, atomically: true, encoding: .utf8)
        } catch {
            session.enqueueLog(
                L10n.text("Couldn’t write control files: \(error.localizedDescription)"),
                type: .error, runID: context.id
            )
            return false
        }

        let coverInput = resolveCoverInputPath(
            job: job,
            session: session,
            tempDir: directory,
            runID: context.id
        )
        let args = finalMuxArguments(
            inputArguments: inputArguments,
            metaFile: metaFile,
            coverInput: coverInput,
            audioMode: audioMode,
            job: job
        )
        let logMessage: String
        let progressTitle: String
        let phase: ConversionPhase
        switch audioMode {
        case .encodeAAC:
            logMessage = L10n.text("Starting full Apple CVBR encoding…")
            progressTitle = L10n.text("Apple AAC encoding")
            phase = .encoding
        case .streamCopy:
            logMessage = L10n.text("Starting final stream copy and MP4 muxing…")
            progressTitle = L10n.text("Final assembly")
            phase = .muxing
        }

        return run(
            args: args,
            session: session,
            context: context,
            progressBase: progress.base,
            progressWeight: progress.weight,
            phaseDuration: duration,
            logMessage: logMessage,
            pacmanTitle: progressTitle,
            phase: phase,
            staging: staging,
            moovSize: headerSize(job: job, group: group, duration: duration),
            executableURL: executableURL
        )
    }

    static func run(
        args: [String],
        session: ConversionSession,
        context: ConversionContext,
        progressBase: Double,
        progressWeight: Double,
        phaseDuration: TimeInterval,
        logMessage: String,
        pacmanTitle: String,
        phase: ConversionPhase = .encoding,
        staging: StagingOutputHandle? = nil,
        moovSize: Int? = nil,
        beforeProcessStart: (() -> Void)? = nil,
        executableURL: URL
    ) -> Bool {
        session.enqueueSegmentReset(title: pacmanTitle, phase: phase, runID: context.id)
        if context.isCancelled { return false }
        session.enqueueLog(logMessage, type: .highlight, runID: context.id)

        var reservation = moovSize
        while true {
            var arguments = args
            if let reservation {
                arguments += ["-moov_size", String(reservation), "-f", "ipod", "/dev/fd/0"]
            }
            let outcome = runOnce(
                args: arguments, session: session, context: context,
                range: EncodingProgress(base: progressBase, weight: progressWeight),
                phaseDuration: phaseDuration, staging: staging,
                retryableSize: reservation == moovSize ? reservation : nil,
                beforeProcessStart: beforeProcessStart, executableURL: executableURL
            )
            switch outcome {
            case .completed: return true
            case .failed: return false
            case .retry(let larger):
                guard !context.isCancelled, let staging, staging.resetForRetry() else { return false }
                session.enqueueLog(
                    L10n.text("The MP4 index is larger than expected. Retrying the final step with more space for the index."),
                    type: .warning, runID: context.id
                )
                reservation = larger
            }
        }
    }

    private enum Attempt {
        case completed, failed
        case retry(headerSize: Int)
    }

    private static func runOnce(
        args: [String], session: ConversionSession, context: ConversionContext,
        range: EncodingProgress, phaseDuration: TimeInterval, staging: StagingOutputHandle?,
        retryableSize: Int?, beforeProcessStart: (() -> Void)?, executableURL: URL
    ) -> Attempt {
        let process = Process()
        process.executableURL = executableURL
        process.arguments = args
        if let staging {
            // Foundation erhält den offenen Staging-Deskriptor als stdin und
            // hält ihn beim Spawn als Dateideskriptor 0 offen. ffmpeg schreibt
            // nach /dev/fd/0 und folgt dadurch keinem austauschbaren Pfad.
            process.standardInput = staging.processInputHandle()
        }
        let pipe = Pipe()
        process.standardError = pipe
        session.enqueueVerboseLog(
            L10n.text("Running the final command: ffmpeg \(args.joined(separator: " "))"),
            runID: context.id
        )

        defer { context.unregister(process) }

        do {
            if let staging, !staging.stillOwnsProtectedOutput() {
                session.enqueueLog(
                    L10n.text("The protected temporary output was replaced before ffmpeg started."),
                    type: .error,
                    runID: context.id
                )
                return .failed
            }
            beforeProcessStart?()
            guard try context.run(process) else { return .failed }
            let outputReader = ProcessPipeReader(handle: pipe.fileHandleForReading)
            try? pipe.fileHandleForWriting.close()
            outputReader.start(state: FFmpegProgressParser()) { parser, data in
                guard let currentSeconds = parser.consume(data), phaseDuration > 0 else { return }
                let progress = min(1, max(0, currentSeconds / phaseDuration))
                session.enqueueProgress(
                    range.map(progress),
                    segmentIndex: 0,
                    segmentProgress: progress,
                    runID: context.id
                )
            }

            process.waitUntilExit()
            let hadBackgroundProcesses = ProcessTerminator
                .terminateRemainingOwnedGroup(process)
            let stderrData = outputReader.waitUntilEOF(timeout: 0.25)
            if context.isCancelled { return .failed }
            if hadBackgroundProcesses {
                session.enqueueLog(
                    L10n.text("Critical error: The tool exited with background processes still running. Discarding the output."),
                    type: .error,
                    runID: context.id
                )
                return .failed
            }
            if outputReader.joinTimedOut || outputReader.failedToReadOutput {
                session.enqueueLog(
                    L10n.text("Critical error: The tool returned incomplete output. Discarding the output."),
                    type: .error,
                    runID: context.id
                )
                return .failed
            }
            if process.terminationStatus == 0 {
                session.enqueueProgress(
                    range.map(1),
                    segmentIndex: 0,
                    segmentProgress: 1,
                    runID: context.id
                )
                return .completed
            }
            let details = String(data: stderrData, encoding: .utf8)?
                .trimmingCharacters(in: .whitespacesAndNewlines)
            if let details, let size = retryableSize,
               let match = details.firstMatch(of: /reserved_moov_size is too small, needed (\d+) additional/),
               let missing = Int32(match.1), missing > 0 {
                let larger = size + Int(missing) + 16_384
                if larger <= Int32.max { return .retry(headerSize: larger) }
            }
            let suffix = details.map { $0.isEmpty ? "" : "\n\($0)" } ?? ""
            session.enqueueLog(
                L10n.text("Critical error during final assembly. Exit code: \(String(process.terminationStatus))\(suffix)"),
                type: .error,
                runID: context.id
            )
            return .failed
        } catch {
            if !context.isCancelled {
                session.enqueueLog(
                    L10n.text("Critical error: \(error.localizedDescription)"),
                    type: .error,
                    runID: context.id
                )
            }
            return .failed
        }
    }

    /// Schreibt den vor Workerstart aufgenommenen Cover-Snapshot in `tempDir`
    /// und liefert seinen Pfad für ffmpeg. Damit liest der Mux weder eine später
    /// ausgetauschte manuelle Bilddatei noch veränderlichen Session-Zustand.
    private static func resolveCoverInputPath(
        job: ConversionJob,
        session: ConversionSession,
        tempDir: URL,
        runID: UUID
    ) -> String? {
        if let data = job.coverData {
            let coverURL = tempDir.appendingPathComponent("cover.img")
            do {
                try data.write(to: coverURL)
                return coverURL.path
            } catch {
                session.enqueueLog(
                    L10n.text("Couldn’t cache the embedded cover. Creating the output without a cover."),
                    type: .warning,
                    runID: runID
                )
                return nil
            }
        }
        return nil
    }
}
