import HoerbuchkloepplerAppSupport
import HoerbuchkloepplerCore
import SwiftUI
import UniformTypeIdentifiers

struct SidebarMetadataView: View {
    @ObservedObject var session: ConversionSession
    let toolStatus: ToolStatus
    let onFileDrop: (NSItemProvider) -> Void
    let showSettings: () -> Void
    private static let contentWidth: CGFloat = 250
    private static let padding: CGFloat = 16

    var body: some View {
        VStack(spacing: 12) {
            ScrollView {
                VStack(spacing: 12) {
                    cover
                    metadata
                }
                .frame(width: Self.contentWidth)
                .padding(.top, Self.padding)
            }
            Button(action: showSettings) {
                Label(L10n.text("Settings"), systemImage: "gearshape")
                    .font(.system(size: 16, weight: .medium))
            }
            .buttonStyle(.bordered)
            systemCheck
                .frame(width: Self.contentWidth)
                .padding(.bottom, Self.padding)
        }
        .frame(width: Self.contentWidth + 2 * Self.padding)
        .background(Color(nsColor: .windowBackgroundColor))
    }

    private var cover: some View {
        VStack {
            ZStack {
                if let image = session.coverImage {
                    Image(nsImage: image).resizable().aspectRatio(contentMode: .fill)
                } else {
                    Color.gray.opacity(0.2)
                    VStack {
                        Image(systemName: "photo.on.rectangle.angled").font(.largeTitle).accessibilityHidden(true)
                        Text(L10n.text("Drop cover here")).font(.caption)
                    }
                    .foregroundStyle(.secondary)
                }
            }
            .frame(width: 140, height: 140)
            .clipShape(RoundedRectangle(cornerRadius: 12))
            .shadow(radius: 5)
            .onDrop(of: [.fileURL], isTargeted: nil) { providers in
                guard let provider = providers.first else { return false }
                onFileDrop(provider)
                return true
            }
            if session.coverImage != nil || session.coverPath != nil {
                Button(action: session.removeCover) {
                    Label(L10n.text("Remove Cover"), systemImage: "trash")
                        .font(.system(size: 11))
                        .foregroundStyle(.red)
                }
                .buttonStyle(.plain)
                .padding(.top, 5)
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
        .padding(.horizontal)
    }

    private func metadataField(_ title: String, icon: String, value: Binding<String>,
                               example: String? = nil) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Image(systemName: icon).frame(width: 16)
                Text(title)
            }
            .font(.system(size: 12, weight: .medium))
            .foregroundStyle(.secondary)
            .accessibilityHidden(true)
            TextField(title, text: value, prompt: Text(example ?? ""))
                .textFieldStyle(.roundedBorder)
                .accessibilityLabel(title)
        }
    }

    private var systemCheck: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(L10n.text("System Check"))
                .font(.system(size: 10, weight: .bold))
                .foregroundStyle(.secondary)
            toolStatusText("FFmpeg", availability: toolStatus.ffmpeg)
            toolStatusText("MediaInfo", availability: toolStatus.mediaInfo)
        }
        .font(.system(size: 10, design: .monospaced))
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding()
        .background(Color.gray.opacity(0.1), in: RoundedRectangle(cornerRadius: 8))
        .padding(.horizontal)
    }

    private func toolStatusText(_ name: String, availability: ToolStatus.Availability) -> some View {
        Text("\(name): \(availability.text)")
            .foregroundColor(availability == .unavailable ? .red : .secondary)
    }
}
