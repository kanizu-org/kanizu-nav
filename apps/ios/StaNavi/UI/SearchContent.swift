import SwiftUI

/// Search over the station's POIs (`search.query`, bilingual prefix and fuzzy match in the core).
struct SearchContent: View {
    let query: String
    let results: [Poi]
    let purpose: SearchPurpose
    let lang: Lang
    let floorName: (String?) -> String
    let canUseCurrentLocation: Bool
    let hereFloor: String?
    var mySpots: [ResolvedMySpot] = []
    let onQuery: (String) -> Void
    let onSubmit: () -> Void
    let onPick: (Poi) -> Void
    var onPickSavedSpot: (String) -> Void = { _ in }
    let onCurrentLocation: () -> Void
    let onPickOnMap: () -> Void
    let onCancel: () -> Void
    @FocusState private var focused: Bool

    private var endpointSlot: RouteEndpointSlot? {
        if case .pickEndpoint(let slot, _) = purpose { return slot }
        return nil
    }

    var body: some View {
        let showShortcuts = endpointSlot != nil && query.isBlank
        let showMySpots = query.isBlank && !mySpots.isEmpty
        VStack(alignment: .leading, spacing: 0) {
            if let slot = endpointSlot {
                let title = (slot == .origin ? Str.chooseStart : Str.chooseDestination).get(lang)
                Text(title)
                    .font(SnText.headline)
                    .foregroundStyle(SnColor.ink)
                    .padding(.horizontal, SnSpace.s4)
                    .padding(.top, SnSpace.s4)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("search.purposeTitle")
            }

            HStack(spacing: SnSpace.s2) {
                HStack(spacing: SnSpace.s2) {
                    Image(systemName: "magnifyingglass").foregroundStyle(SnColor.ink3).accessibilityHidden(true)
                    TextField(Str.searchPlaceholder.get(lang), text: Binding(get: { query }, set: onQuery))
                        .font(SnText.body)
                        .foregroundStyle(SnColor.ink)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .submitLabel(.search)
                        .onSubmit {
                            if endpointSlot == nil && !query.isBlank {
                                focused = false
                                onSubmit()
                            }
                        }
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

            if showShortcuts {
                VStack(alignment: .leading, spacing: 0) {
                    if canUseCurrentLocation {
                        ShortcutRow(
                            systemName: "location.fill",
                            iconBackground: SnColor.routeSoft,
                            iconForeground: SnColor.route,
                            title: Str.here.get(lang),
                            subtitle: hereFloor,
                            identifier: "search.shortcut.currentLocation",
                            action: {
                                focused = false
                                onCurrentLocation()
                            }
                        )
                        Divider()
                            .padding(.leading, 34 + SnSpace.s3)
                    }
                    ShortcutRow(
                        systemName: "mappin.and.ellipse",
                        iconBackground: SnColor.brandSoft,
                        iconForeground: SnColor.brand,
                        title: Str.pickOnMap.get(lang),
                        subtitle: nil,
                        identifier: "search.shortcut.pickOnMap",
                        action: {
                            focused = false
                            onPickOnMap()
                        }
                    )
                }
                .padding(.horizontal, SnSpace.s4)
                Divider()
            }

            if results.isEmpty && !showShortcuts && !showMySpots {
                VStack(alignment: .leading, spacing: SnSpace.s1) {
                    Text(Str.noResults.get(lang)).font(SnText.headline).foregroundStyle(SnColor.ink)
                    Text(Str.noResultsHint.get(lang)).font(SnText.callout).foregroundStyle(SnColor.ink3)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(SnSpace.s6)
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("search.empty")
            }
            List {
                if showMySpots {
                    Section(MySpotStrings.mySpots.get(lang)) {
                        ForEach(mySpots) { resolved in
                            ShortcutRow(
                                systemName: "star.fill",
                                iconBackground: SnColor.starSoft,
                                iconForeground: SnColor.star,
                                title: resolved.spot.name,
                                subtitle: resolved.floorShortName ?? MySpotStrings.mapPoint.get(lang),
                                identifier: "search.mySpot.\(resolved.spot.id)",
                                action: {
                                    focused = false
                                    onPickSavedSpot(resolved.spot.id)
                                }
                            )
                        }
                    }
                }
                ForEach(results) { poi in
                    Button { onPick(poi) } label: {
                        HStack(spacing: SnSpace.s3) {
                            StaNaviIcon(iconId: poi.stanaviIcon, category: poi.category, size: 28)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(poi.name.get(lang))
                                    .font(SnText.body.weight(.medium))
                                    .foregroundStyle(SnColor.ink)
                                    .lineLimit(1)
                                    .environment(\.locale, lang.locale)
                                Text(([categoryLabel(poi.category).get(lang)] + [poi.name.other(lang)].compactMap { $0 }).joined(separator: " · "))
                                    .font(SnText.caption)
                                    .foregroundStyle(SnColor.ink3)
                                    .lineLimit(1)
                                    .environment(\.locale, lang == .ja ? lang.locale : japaneseSignageLocale)
                            }
                            Spacer(minLength: 0)
                            Tag(text: floorName(poi.levelId), background: SnColor.ink, foreground: SnColor.onAccent)
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityElement(children: .combine)
                    .accessibilityAddTraits(.isButton)
                    .accessibilityIdentifier("search.result.\(poi.poiId)")
                }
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

private struct ShortcutRow: View {
    let systemName: String
    let iconBackground: Color
    let iconForeground: Color
    let title: String
    let subtitle: String?
    let identifier: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: SnSpace.s3) {
                Image(systemName: systemName)
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(iconForeground)
                    .frame(width: 34, height: 34)
                    .background(iconBackground, in: Circle())
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(SnText.body.weight(.medium))
                        .foregroundStyle(SnColor.ink)
                        .lineLimit(1)
                    if let subtitle, !subtitle.isBlank {
                        Text(subtitle)
                            .font(SnText.caption)
                            .foregroundStyle(SnColor.ink3)
                            .lineLimit(1)
                    }
                }
                Spacer(minLength: 0)
                Image(systemName: "chevron.right")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(SnColor.ink3)
                    .accessibilityHidden(true)
            }
            .padding(.vertical, SnSpace.s2)
            .frame(minHeight: SnSpace.hit)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
        .accessibilityIdentifier(identifier)
    }
}
