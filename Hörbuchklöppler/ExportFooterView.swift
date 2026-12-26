import HoerbuchkloepplerCore
import SwiftUI

struct ExportFooterView: View {
    let chapterCountText: String?
    let totalDuration: TimeInterval
    let busyMessage: String?
    let canExport: Bool
    let canOpenCLI: Bool
    let cliHelp: String
    let export: () -> Void
    let cancelWork: () -> Void
    let openCLI: () -> Void

    var body: some View {
        VStack(spacing: 0) {
            Divider()
            if let busyMessage {
                HStack(spacing: 12) {
                    ProgressView(busyMessage)
                        .controlSize(.small)
                        .lineLimit(1)
                    Button(L10n.text("Cancel"), action: cancelWork).fixedSize()
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .padding(.horizontal, 16)
            } else {
                HStack(spacing: 12) {
                    HStack {
                        if let chapterCountText {
                            Text("\(chapterCountText) · \(durationText)")
                                .font(.system(size: 11))
                                .monospacedDigit()
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)

                    Button(action: export) {
                        Text(L10n.text("Create Audiobook"))
                            .fontWeight(.semibold)
                            .frame(minWidth: 140)
                    }
                    .keyboardShortcut("r", modifiers: .command)
                    .buttonStyle(.borderedProminent)
                    .buttonBorderShape(.roundedRectangle)
                    .controlSize(.large)
                    .disabled(!canExport)

                    Button(action: openCLI) {
                        Label("CLI", systemImage: "terminal")
                            .font(.system(size: 12))
                            .foregroundStyle(.secondary)
                            .padding(.horizontal, 7)
                            .frame(height: 28)
                    }
                    .buttonStyle(WindowActionButtonStyle())
                    .disabled(!canOpenCLI)
                    .help(cliHelp)
                    .accessibilityHint(cliHelp)
                    .frame(maxWidth: .infinity, alignment: .trailing)
                }
                .frame(maxHeight: .infinity)
                .padding(.horizontal, 16)
            }
        }
        .frame(height: 64)
        .background(Color(nsColor: .windowBackgroundColor))
    }

    private var durationText: String {
        let formatter = DateComponentsFormatter()
        var calendar = Calendar(identifier: .gregorian)
        calendar.locale = L10n.language.locale
        formatter.calendar = calendar
        formatter.allowedUnits = totalDuration < 60 ? [.second] : [.hour, .minute]
        formatter.unitsStyle = .abbreviated
        return formatter.string(from: totalDuration) ?? "–"
    }
}
