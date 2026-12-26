import HoerbuchkloepplerCore
import AppKit

public enum WindowAlert {
    case error(title: String, message: String)
    case openProject(URL)
    case retryImport
    case overwrite(filenames: [String])

    var title: String {
        switch self {
        case .error(let title, _): title
        case .openProject: L10n.text("Open Project?")
        case .retryImport: L10n.text("Import Timed Out")
        case .overwrite: L10n.text("File Already Exists")
        }
    }

    var message: String {
        switch self {
        case .error(_, let message):
            message
        case .openProject(let url):
            L10n.text("\(url.lastPathComponent) will replace the current audiobook. Any unsaved changes will be lost.")
        case .retryImport:
            L10n.text("Some dropped files were still unavailable after 60 seconds. The new import was discarded. Your current audiobook is unchanged.")
        case .overwrite(let filenames):
            L10n.text("These output files already exist:\n\(filenames.joined(separator: "\n"))\n\nDo you want to overwrite them?")
        }
    }

    @MainActor func makeAlert() -> NSAlert {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = message
        let action: String
        switch self {
        case .error:
            alert.addButton(withTitle: "OK")
            return alert
        case .retryImport: action = L10n.text("Retry")
        case .openProject: action = L10n.text("Open Project")
        case .overwrite: action = L10n.text("Overwrite")
        }
        let primary = alert.addButton(withTitle: action)
        switch self {
        case .openProject, .overwrite:
            primary.hasDestructiveAction = true
            primary.keyEquivalent = ""
        case .error, .retryImport: break
        }
        alert.addButton(withTitle: L10n.text("Cancel")).keyEquivalent = "\u{1b}"
        return alert
    }
}
