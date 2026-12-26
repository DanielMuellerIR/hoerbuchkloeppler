import Foundation

/// App, CLI und Hintergrundaufgaben verwenden bis zum Neustart dieselbe Sprache.
/// Entscheidend ist die erste Sprache, auch wenn Deutsch weiter hinten steht.
public enum L10n {
    public enum Language: String, Sendable {
        case german = "de"
        case english = "en"

        init(preferences: [String]) {
            guard let first = preferences.first else { self = .english; return }
            self = Locale.Language(identifier: first).languageCode == .german ? .german : .english
        }

        public var locale: Locale { Locale(identifier: rawValue) }

        func text(_ value: String.LocalizationValue) -> String {
            // Die Sprache der Ressource bestimmt auch die Übersetzung. Bei
            // String(localized:bundle:locale:) beträfe die Wahl nur die Formatierung.
            String(localized: LocalizedStringResource(value, locale: locale, bundle: .atURL(Bundle.module.bundleURL)))
        }
    }

    public static let language = Language(preferences: Locale.preferredLanguages)

    public static func text(_ value: String.LocalizationValue) -> String {
        language.text(value)
    }
}
