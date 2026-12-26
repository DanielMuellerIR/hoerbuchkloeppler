import Darwin
import Foundation

enum ConversionOutputError: LocalizedError {
    case destinationChanged(URL)
    case destinationInaccessible(URL, Int32)
    case destinationDirectoryChanged(URL)
    case destinationDirectoryInaccessible(URL, Int32)
    case destinationIsDirectory(URL)
    case destinationAliasesInput(URL, URL)
    case destinationBusy(URL)
    case lockFailed(URL, Int32)
    case restoreFailed(URL, recoveryURL: URL?, errno: Int32)
    case stagingChanged(URL)
    case sourceChanged(URL)
    case sourceInaccessible(URL, Int32)
    case invalidChapterTime(URL)
    case noInputFiles

    var errorDescription: String? {
        switch self {
        case .noInputFiles:
            return L10n.text("There are no audio files to convert.")
        case .destinationChanged(let url):
            return L10n.text("The output file has changed since confirmation: \(url.path)")
        case .destinationInaccessible(let url, let number):
            return
                L10n.text("The output file cannot be checked safely: \(url.path) (\(Self.reason(number)))")
        case .destinationDirectoryChanged(let url):
            return L10n.text("The output folder has been replaced since planning: \(url.path)")
        case .destinationDirectoryInaccessible(let url, let number):
            return
                L10n.text("The output folder cannot be checked safely: \(url.path) (\(Self.reason(number)))")
        case .destinationIsDirectory(let url):
            return L10n.text("The destination is a folder and will not be replaced: \(url.path)")
        case .destinationAliasesInput(let output, let input):
            return L10n.text("The output points to an input file: \(output.path) → \(input.path)")
        case .destinationBusy(let url):
            return L10n.text("Another instance of Hörbuchklöppler is already using this destination: \(url.path)")
        case .lockFailed(let url, let number):
            return
                L10n.text("Couldn’t reserve exclusive access to the destination: \(url.path) (\(Self.reason(number)))")
        case .restoreFailed(let url, let recoveryURL, let number):
            let recovery =
                recoveryURL.map {
                    L10n.text(" The displaced item is available for manual recovery at \($0.path).")
                } ?? ""
            return
                L10n.text("Couldn’t restore the output file after it changed: \(url.path) (\(Self.reason(number))).\(recovery)")
        case .stagingChanged(let url):
            return
                L10n.text("The temporary output file was replaced during the final move and has been left untouched: \(url.path)")
        case .sourceChanged(let url):
            return L10n.text("An input file has changed since planning: \(url.path)")
        case .sourceInaccessible(let url, let number):
            return
                L10n.text("An input file cannot be read safely: \(url.path) (\(Self.reason(number)))")
        case .invalidChapterTime(let url):
            return L10n.text("Couldn’t write chapter times for \(url.lastPathComponent)")
        }
    }

    private static func reason(_ number: Int32) -> String {
        String(cString: strerror(number))
    }
}
