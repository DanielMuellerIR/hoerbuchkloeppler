import HoerbuchkloepplerCore
import SwiftUI

struct MetadataSelectionView: View {
    @ObservedObject var session: ConversionSession
    @Environment(\.dismiss) var dismiss

    var body: some View {
        VStack(spacing: 20) {
            Text("Metadaten vervollständigen")
                .font(.headline)

            Text("Wählen Sie einen gefundenen Wert oder tragen Sie die Metadaten manuell ein.")
                .font(.subheadline).foregroundColor(.secondary)
                .multilineTextAlignment(.center)
                .padding(.horizontal)

            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("Hörbuch Titel").font(.system(size: 14, weight: .bold))
                        TextField("Titel manuell eingeben", text: $session.title).textFieldStyle(.roundedBorder)
                    }
                    SelectionSection(label: "Gefundene Titel", candidates: session.titleCandidates) { session.title = $0 }

                    VStack(alignment: .leading, spacing: 6) {
                        Text("Autor").font(.system(size: 14, weight: .bold))
                        TextField("Autor manuell eingeben", text: $session.author).textFieldStyle(.roundedBorder)
                    }
                    SelectionSection(label: "Gefundene Autoren", candidates: session.authorCandidates) { session.author = $0 }
                }
                .padding(.horizontal)
                .padding(.vertical, 4)
            }

            Button("Fertig") {
                dismiss()
            }
            .buttonStyle(.borderedProminent)
        }
        .padding(.vertical, 24)
        .frame(width: 500, height: 600)
    }
}

struct SelectionSection: View {
    let label: String
    let candidates: [TagCandidate]
    let onSelect: (String) -> Void

    var body: some View {
        VStack(alignment: .leading) {
            Text(label).font(.system(size: 14, weight: .bold))

            if candidates.isEmpty {
                Text("Keine passenden Tags gefunden").font(.caption).foregroundColor(.gray)
            } else {
                let grouped = Dictionary(grouping: candidates, by: \.type)

                VStack(alignment: .leading, spacing: 10) {
                    ForEach(grouped.keys.sorted(), id: \.self) { type in
                        VStack(alignment: .leading) {
                            Text(type).font(.caption2).foregroundColor(.blue).bold()
                            ForEach(grouped[type] ?? []) { candidate in
                                HStack(alignment: .top) {
                                    Text("\(candidate.key): \(candidate.value)")
                                        .font(.system(size: 12))
                                        .fixedSize(horizontal: false, vertical: true)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                    Button("Wählen") { onSelect(candidate.value) }
                                        .buttonStyle(.bordered)
                                        .controlSize(.small)
                                }
                                .padding(4)
                                .background(Color.gray.opacity(0.1))
                                .cornerRadius(4)
                            }
                        }
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding()
        .background(Color.gray.opacity(0.05))
        .cornerRadius(8)
    }
}
