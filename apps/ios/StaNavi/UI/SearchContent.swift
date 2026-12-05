import SwiftUI

/// Search over the station's POIs (`search.query`, bilingual prefix and fuzzy match in the core).
struct SearchContent: View {
    let query: String
    let results: [Poi]
    let lang: Lang
    let floorName: (String?) -> String
    let onQuery: (String) -> Void
    let onPick: (Poi) -> Void
    let onCancel: () -> Void
    @FocusState private var focused: Bool

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: SnSpace.s2) {
                HStack(spacing: SnSpace.s2) {
                    Image(systemName: "magnifyingglass").foregroundStyle(SnColor.ink3).accessibilityHidden(true)
                    TextField(Str.searchPlaceholder.get(lang), text: Binding(get: { query }, set: onQuery))
                        .font(SnText.body)
                        .foregroundStyle(SnColor.ink)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .submitLabel(.search)
                        .focused($focused)
                        .accessibilityIdentifier("search.field")
                }
                .padding(.horizontal, SnSpace.s3)
                .frame(minHeight: SnSpace.hit)
                .background(SnColor.fill, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
                SnButton(Str.cancel.get(lang), .soft, small: true, expand: false, action: onCancel)
                    .accessibilityIdentifier("search.cancel")
            }
            .padding(SnSpace.s3)

            if results.isEmpty {
                VStack(alignment: .leading, spacing: SnSpace.s1) {
                    Text(Str.noResults.get(lang)).font(SnText.headline).foregroundStyle(SnColor.ink)
                    Text(Str.noResultsHint.get(lang)).font(SnText.callout).foregroundStyle(SnColor.ink3)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(SnSpace.s6)
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("search.empty")
            }
            List(results) { poi in
                Button { onPick(poi) } label: {
                    HStack(spacing: SnSpace.s3) {
                        Tag(text: floorName(poi.levelId), background: SnColor.ink, foreground: SnColor.onAccent)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(poi.name.get(lang)).font(SnText.body.weight(.medium)).foregroundStyle(SnColor.ink).lineLimit(1)
                            Text(([categoryLabel(poi.category).get(lang)] + [poi.name.other(lang)].compactMap { $0 }).joined(separator: " · "))
                                .font(SnText.caption)
                                .foregroundStyle(SnColor.ink3)
                                .lineLimit(1)
                        }
                        Spacer(minLength: 0)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(.isButton)
                .accessibilityIdentifier("search.result.\(poi.poiId)")
            }
            .listStyle(.plain)
            .scrollDismissesKeyboard(.interactively)
        }
        .task {
            // Once the sheet has grown to its large detent.
            try? await Task.sleep(for: .milliseconds(350))
            focused = true
        }
    }
}
