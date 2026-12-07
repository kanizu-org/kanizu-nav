import SwiftUI

/// First-run non-dismissible Terms & Privacy consent view.
/// Users can inspect the bundled offline Terms of Use and Privacy Policy before tapping Agree & Continue.
struct TermsConsentView: View {
    let lang: Lang
    let onAgree: () -> Void
    @State private var inspectedDoc: LegalDocumentKind?

    var body: some View {
        ZStack {
            Color.black.opacity(0.36)
                .ignoresSafeArea()

            VStack(alignment: .leading, spacing: SnSpace.s4) {
                VStack(alignment: .leading, spacing: SnSpace.s2) {
                    Text(Str.appName.get(lang))
                        .font(SnText.caption)
                        .foregroundStyle(SnColor.brand)
                    Text(Str.consentTitle.get(lang))
                        .font(SnText.title)
                        .foregroundStyle(SnColor.ink)
                        .environment(\.locale, lang.locale)
                        .accessibilityAddTraits(.isHeader)
                    Text(Str.consentBody.get(lang))
                        .font(SnText.body)
                        .foregroundStyle(SnColor.ink2)
                        .environment(\.locale, lang.locale)
                }

                VStack(spacing: 0) {
                    Button {
                        inspectedDoc = .terms
                    } label: {
                        HStack {
                            Text(Str.termsOfUse.get(lang))
                                .font(SnText.callout)
                                .foregroundStyle(SnColor.ink)
                            Spacer()
                            Image(systemName: "chevron.right")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(SnColor.ink3)
                                .accessibilityHidden(true)
                        }
                        .padding(.horizontal, SnSpace.s4)
                        .frame(minHeight: SnSpace.hit)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("consent.terms")

                    Divider().padding(.leading, SnSpace.s4)

                    Button {
                        inspectedDoc = .privacy
                    } label: {
                        HStack {
                            Text(Str.privacyPolicy.get(lang))
                                .font(SnText.callout)
                                .foregroundStyle(SnColor.ink)
                            Spacer()
                            Image(systemName: "chevron.right")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(SnColor.ink3)
                                .accessibilityHidden(true)
                        }
                        .padding(.horizontal, SnSpace.s4)
                        .frame(minHeight: SnSpace.hit)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("consent.privacy")
                }
                .background(SnColor.surface, in: RoundedRectangle(cornerRadius: SnRadius.sm, style: .continuous))

                SnButton(Str.agreeAndContinue.get(lang), .primary, action: onAgree)
                    .accessibilityIdentifier("consent.agree")
            }
            .padding(SnSpace.s4)
            .background(SnColor.paper, in: RoundedRectangle(cornerRadius: SnRadius.sheet, style: .continuous))
            .shadow(color: SnColor.ink.opacity(0.22), radius: 24, y: 8)
            .padding(SnSpace.s4)
            .accessibilityIdentifier("onboarding.consent")
        }
        .accessibilityAddTraits(.isModal)
        .sheet(item: $inspectedDoc) { kind in
            NavigationStack {
                LegalDocumentView(
                    document: AboutContent.legalDocument(kind, lang: lang),
                    lang: lang,
                    onClose: { inspectedDoc = nil }
                )
            }
        }
    }
}

/// 4-card swipeable offline onboarding tutorial, shown once after Terms consent and re-openable via "How to Use".
struct OnboardingTutorialView: View {
    let lang: Lang
    let onComplete: () -> Void
    @State private var page = 0

    var body: some View {
        let cards = AboutContent.tutorialCards(lang: lang)
        VStack(spacing: SnSpace.s3) {
            HStack {
                Text(Str.tutorialTitle.get(lang))
                    .font(SnText.headline)
                    .foregroundStyle(SnColor.ink)
                    .environment(\.locale, lang.locale)
                    .accessibilityAddTraits(.isHeader)
                Spacer()
                Button(Str.tutorialSkip.get(lang), action: onComplete)
                    .font(SnText.callout)
                    .foregroundStyle(SnColor.brand)
                    .frame(minHeight: SnSpace.hit)
                    .accessibilityIdentifier("tutorial.skip")
            }
            .padding(.horizontal, SnSpace.s4)
            .padding(.top, SnSpace.s2)

            TabView(selection: $page) {
                ForEach(cards) { card in
                    VStack(spacing: SnSpace.s4) {
                        VStack(spacing: SnSpace.s2) {
                            ZStack {
                                Circle()
                                    .fill(SnColor.brandSoft)
                                    .frame(width: 88, height: 88)
                                Image(systemName: card.systemImage)
                                    .font(.system(size: 36, weight: .semibold))
                                    .foregroundStyle(SnColor.brand)
                                    .accessibilityHidden(true)
                            }
                            Tag(text: card.placeholderCaption, background: SnColor.fill, foreground: SnColor.ink3)
                        }

                        Text(card.title)
                            .font(SnText.title)
                            .foregroundStyle(SnColor.ink)
                            .multilineTextAlignment(.center)
                            .environment(\.locale, lang.locale)

                        Text(card.body)
                            .font(SnText.body)
                            .foregroundStyle(SnColor.ink2)
                            .multilineTextAlignment(.center)
                            .environment(\.locale, lang.locale)
                    }
                    .padding(SnSpace.s6)
                    .frame(maxWidth: .infinity)
                    .background(SnColor.surface, in: RoundedRectangle(cornerRadius: SnRadius.sheet, style: .continuous))
                    .padding(.horizontal, SnSpace.s4)
                    .tag(card.id)
                }
            }
            .tabViewStyle(.page(indexDisplayMode: .never))

            HStack(spacing: 8) {
                ForEach(cards) { card in
                    Circle()
                        .fill(page == card.id ? SnColor.brand : SnColor.fillPress)
                        .frame(width: page == card.id ? 10 : 7, height: page == card.id ? 10 : 7)
                }
            }
            .padding(.vertical, SnSpace.s2)

            let isLast = page >= cards.count - 1
            SnButton((isLast ? Str.tutorialGetStarted : Str.nextStep).get(lang), .primary) {
                if isLast {
                    onComplete()
                } else {
                    withAnimation {
                        page += 1
                    }
                }
            }
            .padding(.horizontal, SnSpace.s4)
            .padding(.bottom, SnSpace.s4)
            .accessibilityIdentifier("tutorial.primary")
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(SnColor.paper.ignoresSafeArea())
        .accessibilityIdentifier("onboarding.tutorial")
        .accessibilityAddTraits(.isModal)
    }
}

/// Offline viewer for bundled placeholder legal documents (Terms of Use, Privacy Policy, Contact & Feedback).
struct LegalDocumentView: View {
    let document: LegalDocument
    let lang: Lang
    var onClose: (() -> Void)? = nil

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: SnSpace.s3) {
                Tag(text: document.badge, background: SnColor.fill, foreground: SnColor.ink2)
                Text(document.body)
                    .font(SnText.body)
                    .foregroundStyle(SnColor.ink)
                    .environment(\.locale, lang.locale)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(SnSpace.s4)
        }
        .background(SnColor.paper.ignoresSafeArea())
        .navigationTitle(document.title)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if let onClose {
                ToolbarItem(placement: .confirmationAction) {
                    Button(Str.close.get(lang), action: onClose)
                }
            }
        }
    }
}

/// Offline viewer for bundled open-source licence attributions.
struct LicencesView: View {
    let entries: [LicenceEntry]
    let lang: Lang

    var body: some View {
        List {
            Section {
                ForEach(entries) { entry in
                    VStack(alignment: .leading, spacing: SnSpace.s1) {
                        HStack(alignment: .firstTextBaseline, spacing: SnSpace.s2) {
                            Text(entry.name)
                                .font(SnText.callout)
                                .foregroundStyle(SnColor.ink)
                            Spacer(minLength: SnSpace.s2)
                            Tag(text: entry.license, background: SnColor.fill, foreground: SnColor.ink2)
                        }
                        if !entry.notice.isBlank {
                            Text(entry.notice)
                                .font(SnText.caption)
                                .foregroundStyle(SnColor.ink3)
                        }
                    }
                    .padding(.vertical, 2)
                }
            } header: {
                Text(Str.licencesIntro.get(lang))
                    .textCase(nil)
            }
        }
        .navigationTitle(Str.openSourceLicences.get(lang))
        .navigationBarTitleDisplayMode(.inline)
    }
}

#if DEBUG
/// Debug-only inspector listing Q8 unreviewed UI string keys for the active language.
struct Q8InspectorView: View {
    let lang: Lang
    let keys: [String]

    var body: some View {
        List {
            Section {
                if keys.isEmpty {
                    Text(Str.q8AllReviewed.get(lang))
                        .font(SnText.body)
                        .foregroundStyle(SnColor.ink3)
                } else {
                    ForEach(keys, id: \.self) { key in
                        Text(key)
                            .font(.caption.monospaced())
                            .foregroundStyle(SnColor.ink)
                    }
                }
            } header: {
                Text(keys.isEmpty ? Str.q8AllReviewed.get(lang) : Str.q8UnreviewedCount(keys.count).get(lang))
                    .textCase(nil)
            }
        }
        .navigationTitle(Str.q8UnreviewedInspector.get(lang))
        .navigationBarTitleDisplayMode(.inline)
    }
}
#endif
