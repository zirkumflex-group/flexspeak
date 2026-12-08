import SwiftUI

// The shared building blocks, after the desktop's `ui/widgets.rs`. Liquid Glass is for what
// floats above the content (the voice bar, a stream's controls, toolbars) and for the one
// default action of a screen; lists, rows and cards stay flat surfaces.

extension View {
    /// Liquid Glass on iOS 26 and later, a material with a hairline edge before that.
    @ViewBuilder
    func glass<S: Shape>(in shape: S, interactive: Bool = false) -> some View {
        if #available(iOS 26.0, *) {
            glassEffect(interactive ? .regular.interactive() : .regular, in: shape)
        } else {
            background(.regularMaterial, in: shape)
                .overlay(shape.stroke(Palette.hairline, lineWidth: 1))
        }
    }

    /// The default action of a screen (Connect, Start Broadcast): a prominent glass button in
    /// the accent on iOS 26, a filled one before.
    @ViewBuilder
    func prominentButton() -> some View {
        if #available(iOS 26.0, *) {
            buttonStyle(.glassProminent).tint(Palette.accent)
        } else {
            buttonStyle(Toned(tone: .primary, large: true))
        }
    }

    /// A round glass button for a lone icon on a plain background.
    @ViewBuilder
    func glassIconButton() -> some View {
        if #available(iOS 26.0, *) {
            buttonStyle(.glass).buttonBorderShape(.circle)
        } else {
            buttonStyle(.plain)
        }
    }

    /// A settings-style list in the theme's colours.
    func themedList() -> some View {
        scrollContentBackground(.hidden)
            .background(Palette.canvas.ignoresSafeArea())
            .foregroundStyle(Palette.text)
    }

    /// A group that stands alone: a `surface` box with a hairline edge.
    func card(padding: CGFloat = 12) -> some View {
        self.padding(padding)
            .background(Palette.surface, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: Radius.card, style: .continuous)
                    .strokeBorder(Palette.hairline, lineWidth: 1)
            )
    }
}

/// A button on a card or in a row: Primary for the row's action, Secondary beside it, Danger
/// for what stops or removes something.
struct Toned: ButtonStyle {
    enum Tone { case primary, secondary, danger }

    var tone = Tone.secondary
    var large = false

    func makeBody(configuration: Configuration) -> some View {
        Face(tone: tone, large: large, pressed: configuration.isPressed, label: configuration.label)
    }

    private struct Face<Label: View>: View {
        @Environment(\.isEnabled) private var enabled
        let tone: Tone
        let large: Bool
        let pressed: Bool
        let label: Label

        var body: some View {
            label
                .font(large ? .body.weight(.semibold) : .subheadline.weight(.semibold))
                .padding(.horizontal, 14)
                .frame(maxWidth: large ? .infinity : nil, minHeight: large ? 50 : 34)
                .foregroundStyle(ink)
                .background(fill, in: shape)
                .overlay(Palette.wash(pressed ? 0.12 : 0).clipShape(shape))
                // Disabled controls keep their shape and fade, as on desktop.
                .opacity(enabled ? 1 : 0.42)
        }

        private var shape: RoundedRectangle {
            RoundedRectangle(cornerRadius: large ? Radius.card : Radius.control, style: .continuous)
        }

        private var ink: Color {
            switch tone {
            case .primary: Palette.onAccent
            case .secondary: Palette.text
            case .danger: Palette.poor
            }
        }

        private var fill: Color {
            tone == .primary ? Palette.accent : Palette.raised
        }
    }
}

/// A glyph with a strike through it in two tones, as the desktop draws mutes: the glyph stays
/// quiet and only its strike is red, so a channel full of muted people doesn't turn red.
struct Struck: View {
    let symbol: String
    var size: CGFloat = 15
    var ink = Palette.muted

    var body: some View {
        Image(systemName: symbol)
            .font(.system(size: size, weight: .medium))
            .foregroundStyle(ink)
            .overlay {
                Capsule()
                    .fill(Palette.poor)
                    .frame(width: size * 1.45, height: max(1.5, size * 0.12))
                    .rotationEffect(.degrees(45))
            }
            .accessibilityHidden(true)
    }
}

/// A server's round tile: its initials on its own colour.
struct ServerTile: View {
    let name: String
    var size: CGFloat = 30

    var body: some View {
        Text(String(name.prefix(2)).uppercased())
            .font(.system(size: size * 0.4, weight: .bold))
            .foregroundStyle(.white)
            .frame(width: size, height: size)
            .background(Palette.tile(name), in: Circle())
            .accessibilityHidden(true)
    }
}

/// A sidebar section's label: small, strong and faint, in sentence case.
struct Overline: View {
    let title: String

    init(_ title: String) {
        self.title = title
    }

    var body: some View {
        Text(title)
            .font(.caption.weight(.semibold))
            .foregroundStyle(Palette.faint)
            .padding(.horizontal, 8)
            .padding(.top, 10)
            .padding(.bottom, 4)
    }
}

/// A filled dot for what is running now: a stream, your own share.
struct LiveDot: View {
    var on = true

    var body: some View {
        Circle()
            .fill(on ? Palette.live : Palette.faint)
            .frame(width: 8, height: 8)
            .accessibilityHidden(true)
    }
}
