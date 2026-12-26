import SwiftUI
import HoerbuchkloepplerCore

struct OutputPreviewView: View {
    let preview: ConversionPreview
    let onCancel: () -> Void
    let onStart: () -> Void

    private func bytes(_ value: Int64) -> String {
        value.formatted(.byteCount(style: .file, spellsOutZero: false).locale(L10n.language.locale))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(L10n.text("Output Preview")).font(.title2)
            Text(L10n.text("Chapters: \(preview.chapterCount) · \(Int(preview.duration / 3600)) h \(Int(preview.duration.truncatingRemainder(dividingBy: 3600) / 60)) min"))
            ScrollView { VStack(alignment: .leading) { ForEach(preview.outputURLs, id: \.self) { Text($0.path).textSelection(.enabled) } } }.frame(maxHeight: 180)
            Text(L10n.text("Estimated temporary space: \(bytes(preview.tempBytes)) on \(preview.tempVolume.path)"))
            Text(L10n.text("Estimated output size: \(bytes(preview.targetBytes)) on \(preview.targetVolume.path)"))
            if let available = preview.availableTempBytes { Text(L10n.text("Free on temporary volume: \(bytes(available))")) }
            if let available = preview.availableTargetBytes { Text(L10n.text("Free on destination volume: \(bytes(available))")) }
            if preview.sharesVolume { Text(L10n.text("Temporary files and output files share a volume. Allow enough space for both.")) }
            Text(L10n.text("These are estimates. AAC bitrate and additional data can affect the final size.")).font(.caption)
            HStack { Spacer(); Button(L10n.text("Back"), action: onCancel); Button(L10n.text("Start"), action: onStart).buttonStyle(.borderedProminent) }
        }.padding(24).frame(width: 660)
    }
}
