import HoerbuchkloepplerCore

public struct ToolStatus {
    public enum Availability: Equatable {
        case checking
        case available(version: String)
        case unavailable

        public var text: String {
            switch self {
            case .checking: L10n.text("Checking…")
            case .available(let version): "OK (\(version))"
            case .unavailable: L10n.text("Unavailable")
            }
        }
    }

    public enum ExportAvailability: Equatable {
        case checking
        case available
        case unavailable(message: String)
    }

    public let ffmpeg: Availability
    public let mediaInfo: Availability

    public init(ffmpeg: Availability = .checking, mediaInfo: Availability = .checking) {
        self.ffmpeg = ffmpeg
        self.mediaInfo = mediaInfo
    }

    public var exportAvailability: ExportAvailability {
        guard ffmpeg != .checking, mediaInfo != .checking else { return .checking }
        let tools = [("FFmpeg", ffmpeg), ("MediaInfo", mediaInfo)]
        let unavailable = tools.filter { $0.1 == .unavailable }.map { $0.0 }
        guard !unavailable.isEmpty else { return .available }
        return .unavailable(message: L10n.text("""
            To export, the app needs to run both FFmpeg and MediaInfo. Unavailable: \(unavailable.joined(separator: ", ")).

            Hörbuchklöppler includes both tools. Reinstall the app if either is missing or fails to start.

            If the bundled tools are missing, the app can also use Homebrew installations.
            """))
    }
}
