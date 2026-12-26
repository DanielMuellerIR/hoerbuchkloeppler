import HoerbuchkloepplerCore
import SwiftUI

struct MetadataSelectionView: View {
    @ObservedObject var session: ConversionSession
    @Environment(\.dismiss) var dismiss

    var body: some View {
        VStack(spacing: 20) {
            Text(L10n.text("Complete Metadata"))
                .font(.headline)

            Text(L10n.text("Choose a value from the tags or enter the metadata yourself."))
                .font(.subheadline).foregroundColor(.secondary)
                .multilineTextAlignment(.center)
                .padding(.horizontal)

            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(L10n.text("Audiobook Title")).font(.system(size: 14, weight: .bold))
                        TextField(L10n.text("Enter title"), text: $session.title).textFieldStyle(.roundedBorder)
                    }
                    SelectionSection(label: L10n.text("Suggested Titles"), candidates: session.titleCandidates) { session.title = $0 }

                    VStack(alignment: .leading, spacing: 6) {
                        Text(L10n.text("Author")).font(.system(size: 14, weight: .bold))
                        TextField(L10n.text("Enter author"), text: $session.author).textFieldStyle(.roundedBorder)
                    }
                    SelectionSection(label: L10n.text("Suggested Authors"), candidates: session.authorCandidates) { session.author = $0 }
                }
                .padding(.horizontal)
                .padding(.vertical, 4)
            }

            Button(L10n.text("Done")) {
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
                Text(L10n.text("No matching tags found")).font(.caption).foregroundColor(.gray)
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
                                    Button(L10n.text("Choose")) { onSelect(candidate.value) }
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
