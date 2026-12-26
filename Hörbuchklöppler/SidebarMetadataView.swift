import HoerbuchkloepplerAppSupport
import HoerbuchkloepplerCore
import SwiftUI
import UniformTypeIdentifiers

struct SidebarMetadataView: View {
    @ObservedObject var session: ConversionSession
    let toolStatus: ToolStatus
    let onFileDrop: (NSItemProvider) -> Void
    let showSettings: () -> Void
    static let width: CGFloat = 281  // Die Trennlinie liegt außerhalb der Seitenleiste.
    @State private var showsToolDetails = false

    var body: some View {
        GeometryReader { geometry in
            ScrollView {
                VStack(spacing: 13) {
                    // Bei kleiner Fensterhöhe rückt der Systemstatus durch das
                    // kleinere Cover nach oben und bleibt ohne Scrollen sichtbar.
                    cover(size: min(140, max(86, geometry.size.height - 520)))
                    metadata
                    utilities.padding(.top, 8)
                }
                .padding(.horizontal, 31)
                .padding(.vertical, 16)
            }
        }
        .frame(width: Self.width)
        .background(Color(nsColor: .windowBackgroundColor))
    }

    private func cover(size: CGFloat) -> some View {
        ZStack {
            if let image = session.coverImage {
                Image(nsImage: image).resizable().aspectRatio(contentMode: .fill)
                    .accessibilityLabel(L10n.text("Cover"))
            } else {
                Color(nsColor: .unemphasizedSelectedContentBackgroundColor)
                VStack(spacing: 6) {
                    Image(systemName: "photo").font(.system(size: 25)).accessibilityHidden(true)
                    Text(L10n.text("Drop cover here")).font(.caption)
                }
                .foregroundStyle(.secondary)
            }
        }
        .frame(width: size, height: size)
        .clipShape(RoundedRectangle(cornerRadius: session.coverImage == nil ? 10 : 5))
        .onDrop(of: [.fileURL], isTargeted: nil) { providers in
            guard let provider = providers.first else { return false }
            onFileDrop(provider)
            return true
        }
        .frame(maxWidth: .infinity)
        .overlay(alignment: .bottomTrailing) {
            if session.coverImage != nil || session.coverPath != nil {
                Button(action: session.removeCover) {
                    Image(systemName: "trash").frame(width: 28, height: 28)
                }
                .buttonStyle(WindowActionButtonStyle())
                .foregroundStyle(.red)
                .help(L10n.text("Remove Cover"))
                .accessibilityLabel(L10n.text("Remove Cover"))
            }
        }
    }

    private var metadata: some View {
        VStack(alignment: .leading, spacing: 8) {
            metadataField(L10n.text("Title"), icon: "text.alignleft", value: $session.title)
            metadataField(L10n.text("Author"), icon: "person", value: $session.author)
            metadataField("Genre", icon: "music.note", value: $session.genre)
            metadataField(L10n.text("Narrator"), icon: "mic", value: $session.narrator)
            metadataField(L10n.text("Series"), icon: "books.vertical", value: $session.series)
            metadataField(L10n.text("Volume Number"), icon: "number", value: $session.volumeNumber)
            metadataField(L10n.text("Language"), icon: "globe", value: $session.language, example: L10n.text("e.g. en"))
        }
    }

    private func metadataField(_ title: String, icon: String, value: Binding<String>,
                               example: String? = nil) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Image(systemName: icon).frame(width: 16)
                Text(title)
            }
            .font(.system(size: 12, weight: .medium))
            .frame(height: 16)
            .foregroundStyle(.secondary)
            .accessibilityHidden(true)
            TextField(title, text: value, prompt: Text(example ?? ""))
                .textFieldStyle(.roundedBorder)
                .controlSize(.large)
                .font(.system(size: 13))
                .frame(height: 26)
                .accessibilityLabel(title)
        }
    }

    private var utilities: some View {
        let status = systemStatus
        return VStack(spacing: 2) {
            Divider().padding(.bottom, 7)
            Button(action: showSettings) {
                utilityLabel(L10n.text("Settings"), icon: "gearshape", iconColor: .primary)
            }
            .buttonStyle(WindowActionButtonStyle())

            Button {
                showsToolDetails.toggle()
            } label: {
                utilityLabel(status.title, icon: status.icon, iconColor: status.iconColor)
                    .foregroundStyle(status.textColor)
            }
            .buttonStyle(WindowActionButtonStyle())
            .help(status.title)
            .popover(isPresented: $showsToolDetails, arrowEdge: .trailing) { toolDetails }
        }
    }

    private func utilityLabel(_ title: String, icon: String, iconColor: Color) -> some View {
        HStack(spacing: 8) {
            Image(systemName: icon)
                .frame(width: 18)
                .foregroundStyle(iconColor)
                .accessibilityHidden(true)
            Text(title)
                .font(.system(size: 13, weight: .medium))
                .lineLimit(1)
            Spacer(minLength: 4)
            Image(systemName: "chevron.right")
                .font(.system(size: 9, weight: .semibold))
                .foregroundStyle(.tertiary)
                .accessibilityHidden(true)
        }
        .padding(.horizontal, 5)
        .frame(height: 32)
    }

    private var systemStatus: (title: String, icon: String, iconColor: Color, textColor: Color) {
        switch toolStatus.exportAvailability {
        case .checking:
            return (L10n.text("Checking…"), "ellipsis.circle", .secondary, .secondary)
        case .available:
            return (L10n.text("System Ready"), "checkmark.circle", .green, .secondary)
        case .unavailable:
            let missing = [("FFmpeg", toolStatus.ffmpeg), ("MediaInfo", toolStatus.mediaInfo)]
                .filter { $0.1 == .unavailable }.map { $0.0 }
            let title = if missing.count == 1, let name = missing.first {
                L10n.text("\(name) unavailable")
            } else {
                L10n.text("Tools Unavailable")
            }
            return (title, "exclamationmark.triangle", .red, .red)
        }
    }

    private var toolDetails: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(L10n.text("System Check")).font(.headline)
            toolStatusText("FFmpeg", availability: toolStatus.ffmpeg)
            toolStatusText("MediaInfo", availability: toolStatus.mediaInfo)
            if case let .unavailable(message) = toolStatus.exportAvailability {
                Divider()
                Text(message)
                    .font(.callout)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding()
        .frame(width: 320, alignment: .leading)
        .textSelection(.enabled)
    }

    private func toolStatusText(_ name: String, availability: ToolStatus.Availability) -> some View {
        Text("\(name) · \(availability.text)")
            .font(.system(size: 11, design: .monospaced))
            .foregroundStyle(availability == .unavailable ? Color.red : Color.secondary)
    }
}
