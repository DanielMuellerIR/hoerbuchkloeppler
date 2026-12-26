import HoerbuchkloepplerCore
import SwiftUI

struct SettingsView: View {
    @ObservedObject var session: ConversionSession
    @Binding var isPresented: Bool
    @State private var isUnlimited = true
    @State private var maxHours: Int = 10
    @State private var maxSliderUpperBound: Int = 24
    @State private var saveError: String?

    let monoBitrates = ["24k", "32k", "48k", "64k", "96k", "128k"]
    let stereoBitrates = ["48k", "64k", "96k", "128k", "160k", "192k", "256k"]
    let sampleRates = [8000, 16000, 22050, 32000, 44100, 48000]

    private var visibleBitrates: [String] {
        let supported = session.settings.isMono ? monoBitrates : stereoBitrates
        return supported.contains(session.settings.bitrate)
            ? supported
            : [session.settings.bitrate] + supported
    }

    private var visibleSampleRates: [Int] {
        sampleRates.contains(session.settings.sampleRate)
            ? sampleRates
            : [session.settings.sampleRate] + sampleRates
    }

    var body: some View {
        VStack(spacing: 0) {
            Text(L10n.text("Audio Encoding")).font(.headline).padding()
            Form {
                Section(header: Text(L10n.text("Quality Profile"))) {
                    Menu(L10n.text("Apply Profile")) {
                        ForEach(AudioQualityProfile.allCases) { profile in
                            Button(profile.title) { session.settings = profile.applying(to: session.settings) }
                        }
                    }
                    Text(L10n.text("Profiles set the channels, bitrate, and sample rate. You can still change each setting individually."))
                        .font(.caption)
                }
                Section(header: Text(L10n.text("Channels & Quality")).foregroundColor(.secondary)) {
                    Picker(L10n.text("Mode"), selection: $session.settings.isMono) {
                        Text("Mono").tag(true); Text("Stereo").tag(false)
                    }.pickerStyle(.segmented)

                    Picker("Bitrate", selection: $session.settings.bitrate) {
                        ForEach(visibleBitrates, id: \.self) { Text($0).tag($0) }
                    }

                    Picker(L10n.text("Sample Rate"), selection: $session.settings.sampleRate) {
                        ForEach(visibleSampleRates, id: \.self) { Text("\($0) Hz").tag($0) }
                    }
                }

                Section(header: Text(L10n.text("Performance & Optimization")).foregroundColor(.secondary)) {
                    Picker(L10n.text("Concurrent file analyses"), selection: $session.settings.importWorkerLimit) {
                        ForEach(1...8, id: \.self) { Text(String($0)).tag($0) }
                    }
                    Picker(L10n.text("Maximum processes"), selection: $session.settings.workerLimit) {
                        Text(L10n.text("Automatic (up to 4)")).tag(Int?.none)
                        ForEach(1...32, id: \.self) { Text(String($0)).tag(Int?.some($0)) }
                    }
                    Toggle(L10n.text("Parallel encoding and stream copy"), isOn: $session.settings.useParallelEncoding)
                    Text(session.settings.useParallelEncoding
                         ? L10n.text("A single complete file is encoded directly. Otherwise, chapters are encoded in parallel and joined. AAC padding can shift chapter boundaries.")
                         : L10n.text("A single complete file is encoded directly. Otherwise, sections are prepared as WAV files and encoded in one pass. This uses more disk space."))
                        .font(.caption)
                }

                Section(header: Text(L10n.text("Audiobook Loudness"))) {
                    Toggle(L10n.text("Analyze loudness"), isOn: $session.settings.analyzeLoudness)
                    Toggle(L10n.text("Normalize to −18 LUFS"), isOn: $session.settings.normalizeLoudness)
                    Text(L10n.text("Measurement reads the entire book once more. Direct encoding skips temporary WAV files. Normalization preserves dynamics across chapters and parts. The −1 dBTP peak limit may prevent reaching the target."))
                        .font(.caption)
                }

                Section(header: Text(L10n.text("Maximum Duration")).foregroundColor(.secondary)) {
                    Toggle(L10n.text("Unlimited"), isOn: Binding(
                        get: { self.isUnlimited },
                        set: { newValue in
                            self.isUnlimited = newValue
                            session.settings.maxDurationHours = newValue ? nil : maxHours
                        }
                    ))
                    if !isUnlimited {
                        HStack {
                            Text(L10n.text("Max. length: \(maxHours) h"))
                                .frame(width: 120, alignment: .leading)
                            Slider(value: Binding(
                                get: { Double(maxHours) },
                                set: { maxHours = Int($0) }
                            ), in: 1...Double(maxSliderUpperBound), step: 1)
                            .onChange(of: maxHours) { newValue in
                                session.settings.maxDurationHours = max(1, newValue)
                            }
                        }
                    }
                }
            }.formStyle(.grouped).padding()

            Button(L10n.text("Done")) {
                do {
                    try SettingsManager.shared.saveSettings(session.settings)
                    isPresented = false
                } catch {
                    saveError = error.localizedDescription
                }
            }
            .padding().keyboardShortcut(.defaultAction)
        }
        .frame(width: 450)
        .errorAlert(
            L10n.text("Couldn’t Save Settings"),
            message: $saveError,
            fallback: L10n.text("Unknown error")
        )
        .onAppear {
            // Local state sync
            isUnlimited = session.settings.maxDurationHours == nil
            maxHours = session.settings.maxDurationHours ?? 10
            maxSliderUpperBound = max(24, maxHours)
        }
    }
}
