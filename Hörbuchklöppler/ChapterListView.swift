import HoerbuchkloepplerCore
import SwiftUI

struct ChapterListView: View {
    @ObservedObject var session: ConversionSession
    @ObservedObject var preview: ChapterPreviewPlayer
    let chapterCountText: String
    @State private var selectedChapters: Set<UUID> = []
    @State private var renamePrefix = L10n.text("Chapter")
    @State private var showsNumbering = false

    var body: some View {
        if session.audioFiles.isEmpty {
            VStack(spacing: 10) {
                Image(systemName: "music.note").font(.largeTitle).foregroundStyle(.secondary)
                    .accessibilityHidden(true)
                Text(L10n.text("Drop audio files or folders here"))
                    .font(.headline)
                    .foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(Color(nsColor: .controlBackgroundColor))
        } else {
            VStack(spacing: 0) {
                editControls
                Divider()
                if #available(macOS 14, *) {
                    chapterList.alternatingRowBackgrounds()
                } else {
                    chapterList
                }
            }
            .disabled(session.isImporting)
        }
    }

    private var chapterList: some View {
        List(selection: $selectedChapters) {
            ForEach(session.audioFiles) { file in
                chapterRow(file)
                    .tag(file.id)
                    .listRowInsets(EdgeInsets(top: 0, leading: 16, bottom: 0, trailing: 12))
                    .listRowSeparator(.hidden)
                    .contextMenu {
                        Button(L10n.text("Delete chapter"), role: .destructive) { deleteChapter(file.id) }
                    }
            }
            .onMove { offsets, destination in session.moveChapters(from: offsets, to: destination) }
        }
        .listStyle(.plain)
    }

    private var editControls: some View {
        HStack(spacing: 3) {
            Text(chapterCountText)
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(.secondary)
            Spacer()

            actionButton(L10n.text("Number")) { showsNumbering.toggle() }
                .disabled(selectedChapters.isEmpty)
                .help(L10n.text("Number Selection"))
                .popover(isPresented: $showsNumbering) { numberingControls }

            actionButton(L10n.text("Split")) {
                guard let id = preview.playingID, let time = preview.absolutePlaybackTime else { return }
                preview.stop()
                session.splitChapter(id: id, at: time)
            }
            .disabled(!preview.canSplit)
            .help(L10n.text("Split the chapter at the current playback position"))
            actionButton(L10n.text("Merge")) {
                guard let id = selectedChapter?.id else { return }
                preview.stop()
                session.mergeChapterWithNext(id: id)
            }
            .disabled(!canMergeSelectedChapter)
            .help(L10n.text("Merge with the next adjacent section of the same source"))

            Menu {
                Button(L10n.text("Move Chapter Up")) { moveSelection(by: -1) }
                    .disabled(selectedChapter == nil)
                Button(L10n.text("Move Chapter Down")) { moveSelection(by: 1) }
                    .disabled(selectedChapter == nil)
                Divider()
                Button(L10n.text("Delete chapter"), role: .destructive) {
                    if let id = selectedChapter?.id { deleteChapter(id) }
                }
                .disabled(selectedChapter == nil)
                Button(L10n.text("Clear All"), role: .destructive) {
                    preview.stop()
                    selectedChapters.removeAll()
                    session.removeAllChapters()
                }
            } label: {
                Image(systemName: "ellipsis").frame(width: 28, height: 28)
            }
            .menuStyle(.borderlessButton)
            .menuIndicator(.hidden)
            .fixedSize()
            .accessibilityLabel(L10n.text("More Chapter Actions"))
            .help(L10n.text("More Chapter Actions"))
        }
        .padding(.leading, 16)
        .padding(.trailing, 12)
        .frame(height: 45)
        .background(Color(nsColor: .controlBackgroundColor))
    }

    private func actionButton(_ title: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(.secondary)
                .padding(.horizontal, 8)
                .frame(height: 28)
        }
        .buttonStyle(WindowActionButtonStyle())
    }

    private var numberingControls: some View {
        VStack(alignment: .leading, spacing: 10) {
            TextField(L10n.text("Title prefix"), text: $renamePrefix)
                .textFieldStyle(.roundedBorder)
            Button(L10n.text("Number Selection")) {
                session.renameChapters(ids: selectedChapters, prefix: renamePrefix)
                showsNumbering = false
            }
            .keyboardShortcut(.defaultAction)
            .disabled(selectedChapters.isEmpty)
        }
        .padding(12)
        .frame(width: 230)
    }

    private func chapterRow(_ file: AudioFile) -> some View {
        HStack(spacing: 10) {
            Image(systemName: "music.note")
                .foregroundStyle(Color.accentColor)
                .frame(width: 20)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 3) {
                TextField(L10n.text("Chapter title"), text: Binding(
                    get: { session.audioFiles.first(where: { $0.id == file.id })?.chapterTitle ?? file.chapterTitle },
                    set: { session.renameChapter(id: file.id, title: $0) }
                ))
                .textFieldStyle(.plain)
                .font(.system(size: 13, weight: .semibold))
                Text(file.name)
                    .font(.system(size: 11))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            Text(formatDuration(file.duration))
                .font(.system(size: 11))
                .monospacedDigit()
                .foregroundStyle(.secondary)
                .help(L10n.text("Chapter duration"))

            let isPlaying = preview.playingID == file.id
            let playLabel = isPlaying ? L10n.text("Pause playback") : L10n.text("Play chapter")
            Button(action: { preview.toggle(file) }) {
                Image(systemName: isPlaying ? "pause.circle.fill" : "play.circle")
                    .foregroundStyle(.green)
                    .frame(width: 20, height: 24)
            }
            .buttonStyle(WindowActionButtonStyle())
            .help(playLabel)
            .accessibilityLabel(playLabel)

            Button(action: { session.fetchRawMediaInfo(for: file) }) {
                Image(systemName: "info.circle").frame(width: 20, height: 24)
            }
            .buttonStyle(WindowActionButtonStyle())
            .help(L10n.text("File Details"))
            .accessibilityLabel(L10n.text("File Details"))
        }
        .frame(minHeight: 49)
    }

    private var selectedChapter: AudioFile? {
        guard selectedChapters.count == 1, let id = selectedChapters.first else { return nil }
        return session.audioFiles.first { $0.id == id }
    }

    private var canMergeSelectedChapter: Bool {
        guard let id = selectedChapter?.id else { return false }
        return session.canMergeChapterWithNext(id: id)
    }

    private func deleteChapter(_ id: UUID) {
        if preview.playingID == id { preview.stop() }
        selectedChapters.remove(id)
        session.removeChapter(id: id)
    }

    private func moveSelection(by offset: Int) {
        guard let id = selectedChapters.first,
              let index = session.audioFiles.firstIndex(where: { $0.id == id }) else { return }
        let target = index + offset
        guard session.audioFiles.indices.contains(target) else { return }
        session.moveChapters(from: IndexSet(integer: index), to: offset > 0 ? target + 1 : target)
    }

    private func formatDuration(_ seconds: TimeInterval) -> String {
        let total = Int(seconds.rounded())
        let hours = total / 3600
        let minutes = (total % 3600) / 60
        let seconds = total % 60
        return hours > 0 ? String(format: "%d:%02d:%02d", hours, minutes, seconds)
            : String(format: "%d:%02d", minutes, seconds)
    }
}
