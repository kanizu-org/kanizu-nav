import SwiftUI

/// Floating chrome over the map (`.sn-material`): a system material, which
/// drops its blur by itself when Reduce Transparency is on.
struct FloatingMaterial<S: Shape>: ViewModifier {
    let shape: S

    func body(content: Content) -> some View {
        content
            .background(.regularMaterial, in: shape)
            .shadow(color: SnColor.ink.opacity(0.18), radius: 6, y: 2)
    }
}

extension View {
    func material<S: Shape>(_ shape: S) -> some View {
        modifier(FloatingMaterial(shape: shape))
    }
}

/// `.sn-btn--*`: secondary actions are fills, never outlines.
enum ButtonKind {
    case primary, soft, tinted, danger

    var background: Color {
        switch self {
        case .primary: return SnColor.brand
        case .soft: return SnColor.fill
        case .tinted: return SnColor.brandSoft
        case .danger: return SnColor.dangerSoft
        }
    }

    var foreground: Color {
        switch self {
        case .primary: return SnColor.onAccent
        case .soft: return SnColor.ink
        case .tinted: return SnColor.brand
        case .danger: return SnColor.danger
        }
    }
}

struct SnButtonStyle: ButtonStyle {
    let kind: ButtonKind
    var small = false
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(small ? SnText.caption : SnText.callout.weight(.bold))
            .foregroundStyle(enabled ? kind.foreground : SnColor.ink3)
            // At the largest Dynamic Type sizes a long title wraps to a second line, then shrinks a little.
            .lineLimit(2)
            .minimumScaleFactor(0.75)
            .multilineTextAlignment(.center)
            .padding(.vertical, small ? 4 : 6)
            .padding(.horizontal, small ? 14 : SnSpace.s4)
            .frame(minHeight: small ? 36 : SnSpace.hit + 4)
            .background(enabled ? kind.background : SnColor.fill, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
            .opacity(configuration.isPressed ? 0.75 : 1)
            .contentShape(RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
    }
}

/// A full-width filled button.
struct SnButton: View {
    let title: String
    let kind: ButtonKind
    var small = false
    var expand = true
    let action: () -> Void

    init(_ title: String, _ kind: ButtonKind, small: Bool = false, expand: Bool = true, action: @escaping () -> Void) {
        self.title = title
        self.kind = kind
        self.small = small
        self.expand = expand
        self.action = action
    }

    var body: some View {
        Button(action: action) {
            Text(title).frame(maxWidth: expand ? .infinity : nil)
        }
        .buttonStyle(SnButtonStyle(kind: kind, small: small))
    }
}

/// A small filled tag: category, floor code, step-free.
struct Tag: View {
    let text: String
    var background: Color = SnColor.fill
    var foreground: Color = SnColor.ink2

    var body: some View {
        Text(text)
            .font(SnText.caption)
            .foregroundStyle(foreground)
            .lineLimit(1)
            .padding(.horizontal, 8)
            .padding(.vertical, 3)
            .background(background, in: RoundedRectangle(cornerRadius: SnRadius.xs, style: .continuous))
    }
}

/// A round icon button: SF Symbol on screen, `label` for VoiceOver.
struct IconButton: View {
    let systemName: String
    let label: String
    var tint: Color = SnColor.ink
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: systemName)
                .font(.body.weight(.semibold))
                .foregroundStyle(tint)
                .frame(minWidth: SnSpace.hit, minHeight: SnSpace.hit)
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }
}

/// `.sn-segmented`: a filled track with a white thumb. Each option is a button with the selected trait.
struct Segmented<T: Hashable, Content: View>: View {
    let options: [T]
    let selected: T
    let onSelect: (T) -> Void
    let identifier: (T) -> String
    @ViewBuilder let label: (T, Bool) -> Content

    var body: some View {
        HStack(spacing: 3) {
            ForEach(options, id: \.self) { option in
                let active = option == selected
                Button { onSelect(option) } label: {
                    label(option, active)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 8)
                        .background(active ? SnColor.surface : Color.clear, in: RoundedRectangle(cornerRadius: SnRadius.sm, style: .continuous))
                        .shadow(color: active ? SnColor.ink.opacity(0.12) : .clear, radius: 2, y: 1)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(active ? .isSelected : [])
                .accessibilityIdentifier(identifier(option))
            }
        }
        .padding(3)
        .background(SnColor.fill, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
    }
}
