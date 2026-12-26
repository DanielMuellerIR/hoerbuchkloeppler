import Foundation
import Testing
@testable import HoerbuchkloepplerCore

// Unabhängige Solltexte, damit auch eine fehlende Übersetzung auffällt.
func expectedText(_ english: String, de german: String) -> String {
    L10n.language == .german ? german : english
}

enum ExpectedProjectText {
    static let sourceChanged = expectedText(
        "The source has changed",
        de: "Quelle wurde verändert"
    )
    static let linkChanged = expectedText(
        "The link has changed",
        de: "Verknüpfung wurde verändert"
    )
    static let sourceMissing = expectedText(
        "The source is missing or unreadable",
        de: "Quelle fehlt oder ist nicht lesbar"
    )
    static let invalidSources = expectedText(
        "Project sources are missing or have changed.",
        de: "Projektquellen fehlen oder wurden verändert."
    )
    static let bookChanged = expectedText(
        "The audiobook has changed or is already being edited. Try again.",
        de: "Das Hörbuch wurde geändert oder wird bereits bearbeitet. Bitte erneut starten."
    )
    static let unsavedChanges = expectedText(
        "The saved project does not include your latest changes. Save again.",
        de: "Die Projektdatei enthält den Stand vor den letzten Änderungen. Bitte erneut speichern."
    )
    static let durationCheckRequired = expectedText(
        "The duration of the project source must be checked asynchronously before export",
        de: "Dauer der Projektquelle muss vor dem Export asynchron geprüft werden"
    )
    static let modifiedDuringOpen = expectedText(
        "The active project was edited while opening a project. Try opening it again.",
        de: "Das aktive Projekt wurde beim Öffnen bearbeitet. Bitte erneut öffnen."
    )
    static let saveInterrupted = expectedText(
        "Another action interrupted the save. Save again.",
        de: "Das Speichern wurde durch eine andere Aktion unterbrochen; bitte erneut speichern."
    )
    static let changedAfterSave = expectedText(
        "The project file was saved. Another action has since changed the active project.",
        de: "Die Projektdatei wurde geschrieben. Eine andere Aktion hat inzwischen das aktive Projekt verändert."
    )
    static let invalidTimes = expectedText(
        "The project has invalid chapter times or total duration.",
        de: "Kapitelzeiten oder Gesamtdauer des Projekts sind ungültig."
    )
}

@Suite("Sprachwahl und Texte")
struct LocalizationTests {
    @Test("Nur die erste bevorzugte Sprache entscheidet")
    func preferences() {
        for first in ["de", "de-CH", "de_AT", "de-DE"] {
            #expect(L10n.Language(preferences: [first, "en"]) == .german)
        }
        for languages in [[], ["en-GB"], ["fr-CA", "de-DE"], ["ja"], ["en-DE", "de"]] {
            #expect(L10n.Language(preferences: languages) == .english)
        }
    }

    @Test("Übersetzungen erhalten Sonderzeichen in Nutzerdaten")
    func localizedResources() {
        let filename = "Über 100% %@.m4b"
        let chapters = 3
        let message: String.LocalizationValue = "Chapters extracted: \(chapters) from \(filename)."
        #expect(L10n.Language.german.text(message) == "3 Kapitel aus Über 100% %@.m4b extrahiert.")
        #expect(L10n.Language.english.text(message) == "Chapters extracted: 3 from Über 100% %@.m4b.")
        #expect(L10n.Language.german.text("Create Audiobook") == "Hörbuch erzeugen")
        #expect(L10n.Language.english.text("Create Audiobook") == "Create Audiobook")
    }

    @Test("Vorhandene Buchdaten behalten ihre Sprache")
    func storedMetadata() throws {
        for genre in ["Hörbuch", "Audiobook", "Roman"] {
            var book = BookMetadata()
            book.genre = genre
            book.language = "fra"
            let data = try JSONEncoder().encode(book)
            #expect(try JSONDecoder().decode(BookMetadata.self, from: data) == book)
        }
    }
}
