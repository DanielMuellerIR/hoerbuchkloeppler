import Foundation

/// Unveränderlicher Laufzeit-Snapshot für den ffmpeg-Worker. Der Worker liest
/// dadurch nie nebenläufig aus dem Main-Actor-Modell `ConversionSession`.
struct ConversionJob: Sendable {
    let plan: ConversionPlan
    // Der Worker muss die Sperren bis zum letzten Commit beziehungsweise bis
    // zum vollständigen Abbruch halten. Die Eigenschaft wird nur zur Lebensdauer
    // genutzt; die Deskriptoren selbst bleiben im `OutputLeaseSet` gekapselt.
    let outputLeases: OutputLeaseSet
    let settings: AudioSettings
    let title: String
    let author: String
    let genre: String
    let narrator: String
    let series: String
    let volumeNumber: String
    let language: String
    let coverData: Data?
}

struct EncodingProgress: Sendable {
    let base: Double
    let weight: Double

    func map(_ fraction: Double) -> Double {
        FFmpegWrapper.mappedProgress(base: base, weight: weight, phaseProgress: fraction)
    }
}

struct ConversionPipeline: Sendable {
    let job: ConversionJob
    let session: ConversionSession
    let context: ConversionContext

    func start(
        totalDuration: TimeInterval,
        measureBookLoudness: (@Sendable () throws -> LoudnessMeasurement)?
    ) {
        DispatchQueue.global(qos: .userInitiated).async {
            // Die Sperren bleiben auch während der Abbruch- und Restbereinigung aktiv.
            defer { withExtendedLifetime(job.outputLeases) {} }
            let outputs = encodeBook(totalDuration: totalDuration, measureBookLoudness: measureBookLoudness)
            context.finishAfterCancellationCleanup { cancelled in
                context.cleanupResidualStagedOutputs()
                session.enqueueConversionFinished(
                    success: outputs.count == job.plan.groups.count,
                    cancelled: cancelled,
                    completedOutputs: outputs,
                    runID: context.id
                )
            }
        }
    }

    private func encodeBook(
        totalDuration: TimeInterval,
        measureBookLoudness: (@Sendable () throws -> LoudnessMeasurement)?
    ) -> [URL] {
        guard !context.isCancelled else { return [] }
        guard let ffmpeg = ToolLocator.binaryURL(name: "ffmpeg") else {
            session.enqueueLog(
                L10n.text("Couldn’t find ffmpeg in the app bundle, PATH, Homebrew, or MacPorts. Run ./build.sh or install ffmpeg."),
                type: .error,
                runID: context.id
            )
            return []
        }
        let encoder = SegmentEncoder(
            executableURL: ffmpeg,
            session: session,
            context: context,
            settings: job.settings,
            inputSnapshots: job.plan.inputSnapshots
        )
        guard let gain = LoudnessAnalyzer.gain(for: job, encoder: encoder, measure: measureBookLoudness) else {
            return []
        }

        var outputs: [URL] = []
        var completedDuration: TimeInterval = 0
        for (index, files) in job.plan.groups.enumerated() {
            let duration = files.reduce(0) { $0 + $1.duration }
            let progress = EncodingProgress(
                base: totalDuration > 0 ? completedDuration / totalDuration : 0,
                weight: totalDuration > 0 ? duration / totalDuration : 1
            )
            guard let output = convertGroup(
                index: index,
                files: files,
                encoder: encoder,
                gain: gain,
                duration: duration,
                progress: progress
            ) else { break }
            outputs.append(output)
            completedDuration += duration
        }
        return outputs
    }

    private func convertGroup(
        index: Int,
        files: [AudioFile],
        encoder: SegmentEncoder,
        gain: Double,
        duration: TimeInterval,
        progress: EncodingProgress
    ) -> URL? {
        guard !context.isCancelled else { return nil }
        let destination = job.plan.outputURLs[index]
        do {
            try ConversionPlanner.validateInputSnapshots(for: files, expected: job.plan.inputSnapshots)
        } catch {
            session.enqueueLog("\(error.localizedDescription)", type: .error, runID: context.id)
            return nil
        }

        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("HB_Temp_\(UUID().uuidString)")
        do {
            try OwnedTemporaryDirectory.create(directory)
        } catch {
            session.enqueueLog(
                L10n.text("Couldn’t create the temporary working directory: \(error.localizedDescription)"),
                type: .error,
                runID: context.id
            )
            return nil
        }
        context.registerTempDirectory(directory)
        defer { context.removeTempDirectory(directory) }

        guard let staging = prepareStaging(for: destination, at: index) else { return nil }
        let input: FFmpegMuxer.Input
        let muxProgress: EncodingProgress
        let audioMode: MuxAudioMode
        if let source = job.plan.directSource {
            input = .source(source)
            audioMode = .encodeAAC(settings: job.settings, gainDB: gain)
            muxProgress = progress
        } else {
            let parallel = job.settings.useParallelEncoding
            let segmentWeight = progress.weight * (parallel ? 0.9 : 0.2)
            guard let segments = encoder.encode(
                files, in: directory, mode: parallel ? .encodeAAC(gainDB: gain) : .decodeWAV,
                progress: EncodingProgress(base: progress.base, weight: segmentWeight)
            ) else {
                context.discardStagedOutput(staging.url)
                return nil
            }
            input = .segments(segments)
            audioMode = parallel ? .streamCopy : .encodeAAC(settings: job.settings, gainDB: gain)
            muxProgress = EncodingProgress(base: progress.base + segmentWeight, weight: progress.weight - segmentWeight)
        }
        guard FFmpegMuxer.mux(
            input, group: files, directory: directory, staging: staging, job: job,
            session: session, context: context, executableURL: encoder.executableURL,
            audioMode: audioMode, progress: muxProgress, duration: duration
        ), !context.isCancelled, let size = FileSystemEntry.nonemptyFileSize(staging.url) else {
            context.discardStagedOutput(staging.url)
            if !context.isCancelled {
                session.enqueueLog(
                    L10n.text("Critical error creating \(destination.lastPathComponent). Conversion stopped."),
                    type: .error,
                    runID: context.id
                )
            }
            return nil
        }

        // Im Direktlauf liest erst der Mux die Quelle. Die Abschlussprüfung
        // des Segment-Encoders findet dort nicht statt.
        if case .source = input {
            do {
                try ConversionPlanner.validateInputSnapshots(for: files, expected: job.plan.inputSnapshots)
            } catch {
                context.discardStagedOutput(staging.url)
                session.enqueueLog(error.localizedDescription, type: .error, runID: context.id)
                return nil
            }
        }

        // MediaInfo untersucht die fertige Staging-Datei vor der atomaren Übernahme.
        logStagedMediaInfo(staging.url)
        guard commit(staging, at: index) else { return nil }

        session.enqueueLog(L10n.text("File created successfully!"), type: .highlight, runID: context.id)
        session.enqueueLog(L10n.text("Name: \(destination.lastPathComponent)"), type: .info, runID: context.id)
        session.enqueueLog(L10n.text("Path: \(destination.path)"), type: .info, runID: context.id)
        session.enqueueLog(L10n.text("Size: \(FFmpegWrapper.formatFileSize(size))"), type: .info, runID: context.id)
        return destination
    }

    private func prepareStaging(for destination: URL, at index: Int) -> StagingOutputHandle? {
        do {
            try ConversionPlanner.validateOutputDirectorySnapshot(
                for: destination,
                expected: job.plan.outputDirectorySnapshots[index]
            )
        } catch {
            session.enqueueLog("\(error.localizedDescription)", type: .error, runID: context.id)
            return nil
        }

        OutputCleanup.removeOrphans(for: destination) { message in
            session.enqueueLog(message, type: .highlight, runID: context.id)
        }
        do {
            let staging = try OutputStaging.createProtectedOutput(for: destination)
            context.registerStagedOutput(staging.url, ownership: staging.ownership)
            return staging
        } catch {
            session.enqueueLog(
                L10n.text("Couldn’t create the temporary output file with exclusive access: \(error.localizedDescription)"),
                type: .error,
                runID: context.id
            )
            return nil
        }
    }

    enum StagedMediaInfoOutcome: Equatable {
        case output(String)
        case empty
        case cancelled
        case timedOut
        case exitStatus(Int32)
        case failed(String)
    }

    static func readStagedMediaInfo(
        for url: URL,
        executableURL: URL,
        context: ToolProcessContext
    ) -> StagedMediaInfoOutcome {
        let result = ProcessRunner.capture(
            executableURL: executableURL,
            arguments: [url.path],
            environment: MediaInfoService.utf8Environment(),
            context: context,
            timeout: 10
        )
        switch result {
        case .completed(let status, let data) where status == 0:
            guard let output = MediaInfoService.decodeText(from: data)?
                .trimmingCharacters(in: .whitespacesAndNewlines),
                  !output.isEmpty else { return .empty }
            return .output(output)
        case .cancelled:
            return .cancelled
        case .timedOut:
            return .timedOut
        case .completed(let status, _):
            return .exitStatus(status)
        case .failed(let reason):
            return .failed(reason)
        }
    }

    private func logStagedMediaInfo(_ url: URL) {
        guard let executable = ToolLocator.binaryURL(name: "mediainfo"),
              !context.isCancelled else { return }
        switch Self.readStagedMediaInfo(for: url, executableURL: executable, context: context) {
        case .output(let output):
            guard !context.isCancelled else { return }
            session.enqueueLog(L10n.text("--- MediaInfo properties ---\n") + output, type: .dim, runID: context.id)
            session.enqueueLog(
                L10n.text("MediaInfo incorrectly reports the bitrate mode of aac_at/CVBR as “Constant”. The audio uses Apple constrained variable bitrate throughout."),
                type: .dim,
                runID: context.id
            )
        case .empty, .cancelled:
            break
        case .timedOut:
            session.enqueueVerboseLog(
                L10n.text("MediaInfo analysis timed out after 10 seconds. Saving the completed output anyway."),
                runID: context.id
            )
        case .exitStatus(let status):
            session.enqueueVerboseLog(
                L10n.text("MediaInfo analysis ended with exit code \(String(status)). Saving the completed output anyway."),
                runID: context.id
            )
        case .failed(let reason):
            session.enqueueVerboseLog(L10n.text("Skipped MediaInfo analysis: \(reason)"), runID: context.id)
        }
    }

    private func commit(_ staging: StagingOutputHandle, at index: Int) -> Bool {
        let destination = job.plan.outputURLs[index]
        let expectedDestination = job.plan.outputSnapshots[index]
        do {
            var displacedOutputRemoved = true
            let committed = try context.performCommit(isLastOutput: index == job.plan.groups.count - 1) {
                displacedOutputRemoved = try OutputCommit.publish(
                    staging.url,
                    to: destination,
                    expectedDestination: expectedDestination,
                    expectedDestinationDirectory: job.plan.outputDirectorySnapshots[index],
                    expectedStagingOwnership: staging.ownership
                )
            }
            guard committed else {
                context.discardStagedOutput(staging.url)
                return false
            }
            if displacedOutputRemoved {
                context.completeStagedOutput(staging.url)
            } else {
                if case .existing(let identity) = expectedDestination {
                    context.registerDisplacedOutput(
                        staging.url,
                        expectedIdentity: identity,
                        stagingOwnership: staging.ownership
                    )
                }
                session.enqueueLog(
                    L10n.text("The previous output has been kept as a hidden backup for now: \(staging.url.path)"),
                    type: .warning,
                    runID: context.id
                )
            }
            OutputStaging.clearOwnerMarker(destination)
            return true
        } catch {
            context.handleCommitFailure(error, stagedURL: staging.url)
            session.enqueueLog(
                L10n.text("Couldn’t move the output into place atomically: \(error.localizedDescription)"),
                type: .error,
                runID: context.id
            )
            return false
        }
    }
}
