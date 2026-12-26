import HoerbuchkloepplerAppSupport
import HoerbuchkloepplerCore
import SwiftUI

@main
enum ApplicationEntry {
    @MainActor static func main() {
        // AppKit würde sonst auch eine nachrangige deutsche Sprache für die
        // Systemmenüs wählen. Keine dauerhafte Änderung der Systemeinstellungen.
        let primary = Locale.preferredLanguages.first.map { Locale.Language(identifier: $0) }
        if primary?.languageCode?.identifier != L10n.language.rawValue {
            let defaults = UserDefaults.standard
            var arguments = defaults.volatileDomain(forName: UserDefaults.argumentDomain)
            arguments["AppleLanguages"] = [L10n.language.rawValue]
            defaults.setVolatileDomain(arguments, forName: UserDefaults.argumentDomain)
        }
        HoerbuchkloepplerApp.main()
    }
}

struct HoerbuchkloepplerApp: App {
    @NSApplicationDelegateAdaptor(DocumentOpenDelegate.self) private var documentDelegate

    var body: some Scene {
        WindowGroup(id: DocumentOpenCoordinator.windowID) {
            ContentView()
        }
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 1060, height: 712)
        .windowResizability(.contentMinSize)
        .handlesExternalEvents(matching: ["*"])
        .commands { ChapterUndoCommands() }
    }
}
