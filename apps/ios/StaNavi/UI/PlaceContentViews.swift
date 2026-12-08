import CoreGraphics
import SwiftUI

/// A sidecar hero photo, 16:9 and cropped to fill, loaded once per `photoKey` with `load`;
/// no empty frame while it loads or when it cannot be read.
struct SidecarHero: View {
    let photoKey: String
    let label: String
    let load: () async -> CGImage?
    @State private var image: CGImage?

    var body: some View {
        Group {
            if let image {
                Color.clear
                    .aspectRatio(16.0 / 9.0, contentMode: .fit)
                    .frame(maxWidth: .infinity)
                    .overlay(Image(image, scale: 1, label: Text(label)).resizable().scaledToFill())
                    .clipShape(RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
                    .accessibilityIdentifier("content.hero")
            } else {
                // Zero height, but on screen: `.task` only runs for a view that appears.
                Color.clear.frame(height: 0)
            }
        }
        .task(id: photoKey) {
            image = nil
            image = await load()
        }
    }
}

/// A sidecar photo as a result card's square thumbnail; the category icon until (and unless) it loads.
struct SidecarThumbnail: View {
    let photoKey: String
    let side: CGFloat
    let load: () async -> CGImage?
    let fallback: AnyView
    @State private var image: CGImage?

    var body: some View {
        Group {
            if let image {
                Image(decorative: image, scale: 1)
                    .resizable()
                    .scaledToFill()
                    .frame(width: side, height: side)
                    .clipShape(RoundedRectangle(cornerRadius: SnRadius.xs, style: .continuous))
                    .accessibilityIdentifier("content.thumbnail")
            } else {
                fallback
            }
        }
        .task(id: photoKey) {
            image = nil
            image = await load()
        }
    }
}

/// Loads a sidecar hero photo keyed by `photoKey` and supplies it to `content`, so the caller's
/// `HStack` can render the thumbnail strictly conditionally (`if let image`) with zero phantom
/// spacing while loading or when decoding fails, while `.task(id:)` stays attached to the live row.
struct WithSidecarHero<Content: View>: View {
    let photoKey: String?
    let load: () async -> CGImage?
    @ViewBuilder let content: (CGImage?) -> Content
    @State private var image: CGImage?

    var body: some View {
        content(image)
            .task(id: photoKey) {
                image = nil
                guard let photoKey, !photoKey.isBlank else { return }
                image = await load()
            }
    }
}

/// Compact square sidecar thumbnail image rendered only once decoded.
struct SidecarThumbImage: View {
    let image: CGImage
    let side: CGFloat
    var identifier: String = "nav.arrival.hero"

    var body: some View {
        Image(decorative: image, scale: 1)
            .resizable()
            .scaledToFill()
            .frame(width: side, height: side)
            .clipShape(RoundedRectangle(cornerRadius: SnRadius.sm, style: .continuous))
            .accessibilityIdentifier(identifier)
    }
}

/// Compact square sidecar thumbnail for standalone use; renders `EmptyView()` until loaded.
struct ArrivalSidecarThumbnail: View {
    let photoKey: String
    let side: CGFloat
    let load: () async -> CGImage?
    var identifier: String = "nav.arrival.hero"
    @State private var image: CGImage?

    var body: some View {
        Group {
            if let image {
                SidecarThumbImage(image: image, side: side, identifier: identifier)
            } else {
                EmptyView()
            }
        }
        .task(id: photoKey) {
            image = nil
            image = await load()
        }
    }
}

/// The rich sections of a place's detail sheet, each only when its data is there.
struct PlaceContentSections: View {
    let record: ContentRecord
    let photoKey: String
    let title: String
    let lang: Lang
    let loadHero: () async -> CGImage?
    @Environment(\.openURL) private var openURL

    var body: some View {
        let sections = StoreSections.of(record)
        if sections.any {
            VStack(alignment: .leading, spacing: SnSpace.s2) {
                if sections.hero {
                    SidecarHero(photoKey: photoKey, label: title, load: loadHero)
                }
                if sections.summary, let summary = record.summary {
                    Text(summary)
                        .font(SnText.callout)
                        .foregroundStyle(SnColor.ink)
                        .accessibilityIdentifier("content.summary")
                }
                if sections.badges {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: SnSpace.s1) {
                            ForEach(record.contentBadges, id: \.self) { badge in
                                Tag(text: badge.label.get(lang), background: SnColor.brandSoft, foreground: SnColor.brandInk)
                            }
                        }
                    }
                    .accessibilityIdentifier("content.badges")
                }
                if sections.hours, let hours = record.hours {
                    HStack(spacing: SnSpace.s2) {
                        Text(PlaceContentStrings.hours.get(lang)).font(SnText.caption.weight(.semibold))
                        Text(hours).font(SnText.caption)
                    }
                    .foregroundStyle(SnColor.ink2)
                    .accessibilityElement(children: .combine)
                    .accessibilityIdentifier("content.hours")
                }
                if sections.description, let description = record.description {
                    Text(description)
                        .font(SnText.caption)
                        .foregroundStyle(SnColor.ink2)
                        .accessibilityIdentifier("content.description")
                }
                if sections.contact {
                    HStack(spacing: SnSpace.s2) {
                        if let phone = record.phone, let dial = record.dialablePhone, let tel = URL(string: "tel:" + dial) {
                            SnButton(PlaceContentStrings.call.get(lang) + " " + phone, .soft, small: true, expand: false) { openURL(tel) }
                        }
                        if let site = record.safeURL {
                            SnButton(PlaceContentStrings.website.get(lang), .soft, small: true, expand: false) { openURL(site) }
                        }
                    }
                    .accessibilityIdentifier("content.contact")
                }
            }
            .padding(.horizontal, SnSpace.s4)
        }
    }
}

/// The second line of a result card when the place has rich content (`StoreSections.line`).
struct ContentLine: View {
    let record: ContentRecord?
    let lang: Lang

    var body: some View {
        if let line = StoreSections.line(record, lang) {
            Text(line)
                .font(SnText.caption)
                .foregroundStyle(SnColor.ink2)
                .lineLimit(1)
                .accessibilityIdentifier("content.line")
        }
    }
}
