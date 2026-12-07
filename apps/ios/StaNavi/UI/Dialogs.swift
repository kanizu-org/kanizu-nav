import SwiftUI

/// One action choice inside `SnChoiceDialog`.
struct DialogChoice: Identifiable {
    let id: String
    let label: String
    let kind: ButtonKind
    let onSelect: () -> Void

    init(id: String, label: String, kind: ButtonKind = .soft, onSelect: @escaping () -> Void) {
        self.id = id
        self.label = label
        self.kind = kind
        self.onSelect = onSelect
    }
}

// Each dialog is a full-screen ZStack: a dimmed scrim and a centred card. Over the bottom sheet they are
// presented in a clear `fullScreenCover`; over the bare map they sit in the screen's own ZStack.

/// Shape 1: Informational alert dialog with a single dismiss/OK action.
struct SnAlertDialog: View {
    let title: String
    var bodyText: String? = nil
    let lang: Lang
    var dismissLabel: String? = nil
    let onDismiss: () -> Void
    var identifier: String = "dialog.alert"

    var body: some View {
        ZStack {
            SnColor.ink.opacity(0.32)
                .ignoresSafeArea()
                .onTapGesture(perform: onDismiss)
            VStack(alignment: .leading, spacing: SnSpace.s3) {
                Text(title)
                    .font(SnText.headline)
                    .foregroundStyle(SnColor.ink)
                    .accessibilityAddTraits(.isHeader)
                if let bodyText, !bodyText.isBlank {
                    Text(bodyText)
                        .font(SnText.callout)
                        .foregroundStyle(SnColor.ink2)
                        .fixedSize(horizontal: false, vertical: true)
                }
                SnButton(dismissLabel ?? Str.dialogOk.get(lang), .primary, action: onDismiss)
            }
            .padding(SnSpace.s4)
            .frame(maxWidth: 360, alignment: .leading)
            .background(SnColor.paper, in: RoundedRectangle(cornerRadius: SnRadius.lg, style: .continuous))
            .shadow(color: SnColor.ink.opacity(0.24), radius: 20, y: 8)
            .padding(.horizontal, SnSpace.s4)
            .accessibilityIdentifier(identifier)
        }
        // VoiceOver stays inside the dialog; nothing behind it can be reached until it closes.
        .accessibilityAddTraits(.isModal)
    }
}

/// Shape 2: Confirmation dialog with Cancel + primary or destructive action.
struct SnConfirmDialog: View {
    let title: String
    var bodyText: String? = nil
    let confirmLabel: String
    let lang: Lang
    var cancelLabel: String? = nil
    var destructive: Bool = false
    let onConfirm: () -> Void
    let onCancel: () -> Void
    var identifier: String = "dialog.confirm"

    var body: some View {
        ZStack {
            SnColor.ink.opacity(0.32)
                .ignoresSafeArea()
                .onTapGesture(perform: onCancel)
            VStack(alignment: .leading, spacing: SnSpace.s3) {
                Text(title)
                    .font(SnText.headline)
                    .foregroundStyle(SnColor.ink)
                    .accessibilityAddTraits(.isHeader)
                if let bodyText, !bodyText.isBlank {
                    Text(bodyText)
                        .font(SnText.callout)
                        .foregroundStyle(SnColor.ink2)
                        .fixedSize(horizontal: false, vertical: true)
                }
                HStack(spacing: SnSpace.s2) {
                    SnButton(cancelLabel ?? Str.cancel.get(lang), .soft, action: onCancel)
                    SnButton(confirmLabel, destructive ? .danger : .primary, action: onConfirm)
                }
            }
            .padding(SnSpace.s4)
            .frame(maxWidth: 360, alignment: .leading)
            .background(SnColor.paper, in: RoundedRectangle(cornerRadius: SnRadius.lg, style: .continuous))
            .shadow(color: SnColor.ink.opacity(0.24), radius: 20, y: 8)
            .padding(.horizontal, SnSpace.s4)
            .accessibilityIdentifier(identifier)
        }
        // VoiceOver stays inside the dialog; nothing behind it can be reached until it closes.
        .accessibilityAddTraits(.isModal)
    }
}

/// Shape 3: Action-choice dialog with stacked choices + Cancel.
/// Used for No-position locate ("Pick where I am" / Cancel) and fare-gate disambiguation
/// ("Inside gates" / "Outside gates" / Cancel).
struct SnChoiceDialog: View {
    let title: String
    var bodyText: String? = nil
    let choices: [DialogChoice]
    let lang: Lang
    var cancelLabel: String? = nil
    let onCancel: () -> Void
    var identifier: String = "dialog.choice"

    var body: some View {
        ZStack {
            SnColor.ink.opacity(0.32)
                .ignoresSafeArea()
                .onTapGesture(perform: onCancel)
            VStack(alignment: .leading, spacing: SnSpace.s3) {
                Text(title)
                    .font(SnText.headline)
                    .foregroundStyle(SnColor.ink)
                    .accessibilityAddTraits(.isHeader)
                if let bodyText, !bodyText.isBlank {
                    Text(bodyText)
                        .font(SnText.callout)
                        .foregroundStyle(SnColor.ink2)
                        .fixedSize(horizontal: false, vertical: true)
                }
                VStack(spacing: SnSpace.s2) {
                    ForEach(choices) { choice in
                        SnButton(choice.label, choice.kind, action: choice.onSelect)
                            .accessibilityIdentifier(choice.id)
                    }
                    SnButton(cancelLabel ?? Str.cancel.get(lang), .soft, action: onCancel)
                }
            }
            .padding(SnSpace.s4)
            .frame(maxWidth: 360, alignment: .leading)
            .background(SnColor.paper, in: RoundedRectangle(cornerRadius: SnRadius.lg, style: .continuous))
            .shadow(color: SnColor.ink.opacity(0.24), radius: 20, y: 8)
            .padding(.horizontal, SnSpace.s4)
            .accessibilityIdentifier(identifier)
        }
        // VoiceOver stays inside the dialog; nothing behind it can be reached until it closes.
        .accessibilityAddTraits(.isModal)
    }
}

/// Clean translucent blocking loading overlay shown while a station package is loading or switching
/// so taps cannot race an incomplete load.
struct LoadingOverlay: View {
    let text: String

    var body: some View {
        ZStack {
            SnColor.ink.opacity(0.26)
                .ignoresSafeArea()
                .contentShape(Rectangle())
            HStack(spacing: SnSpace.s3) {
                ProgressView()
                    .tint(SnColor.brand)
                Text(text)
                    .font(SnText.callout)
                    .foregroundStyle(SnColor.ink)
            }
            .padding(.horizontal, SnSpace.s4)
            .padding(.vertical, SnSpace.s3)
            .material(RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel(text)
        .accessibilityIdentifier("loading.overlay")
    }
}
