import AppKit
import HoerbuchkloepplerAppSupport
import HoerbuchkloepplerCore
import SwiftUI

enum ImportSource {
    case filesOrFolders, files, folders
}

struct ProjectToolbar: View {
    @ObservedObject var undoRouter: ChapterUndoRouter
    let isConverting: Bool
    let canSaveProject: Bool
    let openProject: () -> Void
    let saveProject: () -> Void
    let importSources: (ImportSource) -> Void
    let newWindow: () -> Void
    let showSettings: () -> Void

    var body: some View {
        GeometryReader { geometry in
            let showLabels = geometry.size.width >= 900
            HStack(spacing: 0) {
                WindowDragRegion()
                    .frame(width: SidebarMetadataView.width)
                    .background(Color(nsColor: .windowBackgroundColor))
                    .overlay(alignment: .leading) {
                        Text(verbatim: "Hörbuchklöppler")
                            .font(.system(size: 14, weight: .semibold))
                            .padding(.leading, 92)
                            .allowsHitTesting(false)
                    }
                Divider()

                HStack(spacing: 3) {
                    projectButton(L10n.text("Open"), shortcutTitle: L10n.text("Open Project…"),
                                  icon: "folder", showLabel: showLabels, action: openProject)
                        .keyboardShortcut("o", modifiers: [.command, .shift])
                        .disabled(isConverting)
                    projectButton(L10n.text("Save"), shortcutTitle: L10n.text("Save Project…"),
                                  icon: "square.and.arrow.down", showLabel: showLabels, action: saveProject)
                        .keyboardShortcut("s", modifiers: .command)
                        .disabled(!canSaveProject)

                    Divider().frame(height: 17).padding(.horizontal, 7)

                    projectButton(L10n.text("Undo"), icon: "arrow.uturn.backward", action: undoRouter.undo)
                        .disabled(!undoRouter.canUndo)
                    projectButton(L10n.text("Redo"), icon: "arrow.uturn.forward", action: undoRouter.redo)
                        .disabled(!undoRouter.canRedo)

                    WindowDragRegion().frame(minWidth: 12, maxWidth: .infinity)

                    importControls
                        .disabled(isConverting)
                    moreMenu
                }
                .padding(.horizontal, 12)
            }
        }
        .frame(height: 43)
        .background(Color(nsColor: .controlBackgroundColor))
    }

    private func projectButton(_ title: String, shortcutTitle: String? = nil, icon: String,
                               showLabel: Bool = false, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 7) {
                Image(systemName: icon)
                if showLabel { Text(title) }
            }
            .padding(.horizontal, 8)
            .frame(minWidth: 30, minHeight: 28)
        }
        .buttonStyle(WindowActionButtonStyle())
        .accessibilityLabel(shortcutTitle ?? title)
        .help(shortcutTitle ?? title)
    }

    private var importControls: some View {
        HStack(spacing: 0) {
            projectButton(L10n.text("Add"), shortcutTitle: L10n.text("Add Files or Folders…"),
                          icon: "plus", showLabel: true) { importSources(.filesOrFolders) }
                .keyboardShortcut("o", modifiers: .command)

            Menu {
                Button(L10n.text("Audio Files…")) { importSources(.files) }
                Button(L10n.text("Folders…")) { importSources(.folders) }
            } label: {
                Image(systemName: "chevron.down")
                    .font(.system(size: 10, weight: .semibold))
                    .frame(width: 20, height: 28)
            }
            .menuStyle(.borderlessButton)
            .menuIndicator(.hidden)
            .fixedSize()
            .accessibilityLabel(L10n.text("Import Options"))
            .help(L10n.text("Import Options"))
        }
        .foregroundStyle(Color.accentColor)
    }

    private var moreMenu: some View {
        Menu {
            Button(L10n.text("New Window"), action: newWindow)
            Button(L10n.text("Open Project…"), action: openProject)
                .disabled(isConverting)
            Button(L10n.text("Save Project…"), action: saveProject)
                .disabled(!canSaveProject)
            Divider()
            Button(L10n.text("Settings"), action: showSettings)
                .disabled(isConverting)
        } label: {
            Image(systemName: "ellipsis").frame(width: 28, height: 28)
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .fixedSize()
        .accessibilityLabel(L10n.text("More Actions"))
        .help(L10n.text("More Actions"))
    }
}

// Die Systemknöpfe bleiben bei AppKit. Nur die freien Stücke der Leiste ziehen
// das Fenster, sodass darunter etwa Textfelder normal bedienbar bleiben.
private struct WindowDragRegion: NSViewRepresentable {
    func makeNSView(context: Context) -> DragView { DragView() }

    func updateNSView(_ nsView: DragView, context: Context) {}

    final class DragView: NSView {
        override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

        override func mouseDown(with event: NSEvent) {
            guard let window else { return }
            if event.clickCount == 2 {
                switch UserDefaults.standard.string(forKey: "AppleActionOnDoubleClick") {
                case "Minimize": window.performMiniaturize(nil)
                case "None": break
                default: window.performZoom(nil)
                }
            } else {
                window.performDrag(with: event)
            }
        }
    }
}

struct WindowActionButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        Control(label: configuration.label, isPressed: configuration.isPressed, isEnabled: isEnabled)
    }

    private struct Control: View {
        let label: Configuration.Label
        let isPressed: Bool
        let isEnabled: Bool
        @State private var isHovered = false

        var body: some View {
            label
                .background(
                    Color.primary.opacity(isPressed ? 0.13 : isEnabled && isHovered ? 0.07 : 0),
                    in: RoundedRectangle(cornerRadius: 5)
                )
                .contentShape(Rectangle())
                .opacity(isEnabled ? 1 : 0.42)
                .onHover { isHovered = $0 }
        }
    }
}
