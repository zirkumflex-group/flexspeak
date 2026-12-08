import Observation
import SwiftUI

/// The desktop app's five themes (`apps/desktop/src/ui/theme.rs`), each light and dark.
enum ThemeName: String, CaseIterable, Identifiable {
    case flexspeak, grove, ocean, ember, iris

    var id: String { rawValue }
    var title: String { rawValue.capitalized }

    /// What sets a theme apart: its tinted neutrals and its accent. Keep in step with `palette`
    /// in the desktop's theme.rs.
    func tones(dark: Bool) -> Tones {
        switch (self, dark) {
        case (.flexspeak, true):
            Tones(0x14161C, 0x1F222A, 0x282B34, 0x363A45, 0xECEDF2, 0xA6A9B7, 0x7B7F8E, 0x8EA8FF, 0x0B0F1C)
        case (.flexspeak, false):
            Tones(0xF3F4F6, 0xECEEF1, 0xFFFFFF, 0xF1F2F5, 0x1C1D21, 0x5D5F68, 0x81838E, 0x264ADC, 0xFFFFFF)
        case (.grove, true):
            Tones(0x141816, 0x1F2421, 0x222825, 0x2F3632, 0xE8EDE9, 0x9CA69F, 0x707A73, 0x62D39B, 0x07170F)
        case (.grove, false):
            Tones(0xF1F4F1, 0xE8EDE9, 0xFFFFFF, 0xEFF3EF, 0x1A201C, 0x59625C, 0x7C857F, 0x166741, 0xFFFFFF)
        case (.ocean, true):
            Tones(0x12171C, 0x1D232A, 0x20272E, 0x2C353E, 0xE6EDF3, 0x9AA6B2, 0x6F7B87, 0x5CB8EC, 0x06141D)
        case (.ocean, false):
            Tones(0xEFF4F8, 0xE6EDF3, 0xFFFFFF, 0xEDF2F7, 0x17202A, 0x556271, 0x778491, 0x155F8F, 0xFFFFFF)
        case (.ember, true):
            Tones(0x191614, 0x25211E, 0x292420, 0x37302B, 0xF0E9E4, 0xAAA097, 0x7D746C, 0xF39A5E, 0x1C0D04)
        case (.ember, false):
            Tones(0xF7F3F0, 0xF0E9E4, 0xFFFFFF, 0xF5F0EC, 0x241C17, 0x675C54, 0x8C7F75, 0x9C3B00, 0xFFFFFF)
        case (.iris, true):
            Tones(0x16151C, 0x222028, 0x26242D, 0x34313C, 0xECE9F3, 0xA4A0B0, 0x787484, 0xB39DFF, 0x120A24)
        case (.iris, false):
            Tones(0xF4F2F8, 0xECE9F2, 0xFFFFFF, 0xF2F0F7, 0x1E1B26, 0x5F5A6C, 0x847F92, 0x5A3CD2, 0xFFFFFF)
        }
    }
}

struct Tones {
    let canvas, chrome, surface, raised, text, muted, faint, accent, onAccent: UInt32

    init(_ canvas: UInt32, _ chrome: UInt32, _ surface: UInt32, _ raised: UInt32, _ text: UInt32,
         _ muted: UInt32, _ faint: UInt32, _ accent: UInt32, _ onAccent: UInt32) {
        self.canvas = canvas
        self.chrome = chrome
        self.surface = surface
        self.raised = raised
        self.text = text
        self.muted = muted
        self.faint = faint
        self.accent = accent
        self.onAccent = onAccent
    }
}

/// Settings › Appearance: follow the phone, or stay light or dark.
enum Appearance: String, CaseIterable, Identifiable {
    case system, light, dark

    var id: String { rawValue }
    var title: String { rawValue.capitalized }
    var scheme: ColorScheme? {
        switch self {
        case .system: nil
        case .light: .light
        case .dark: .dark
        }
    }
}

/// The chosen theme and appearance. Views read colours through `Palette`, which reads this, so
/// a change redraws them.
@Observable
final class Look {
    static let shared = Look()

    var theme: ThemeName {
        didSet { UserDefaults.standard.set(theme.rawValue, forKey: "theme") }
    }
    var appearance: Appearance {
        didSet { UserDefaults.standard.set(appearance.rawValue, forKey: "appearance") }
    }

    private init() {
        let stored = UserDefaults.standard
        theme = stored.string(forKey: "theme").flatMap(ThemeName.init) ?? .flexspeak
        appearance = stored.string(forKey: "appearance").flatMap(Appearance.init) ?? .system
    }
}

/// The current theme's tokens, as docs/design-system.md names them. Each colour follows the
/// light or dark appearance by itself.
enum Palette {
    /// Window background, behind cards.
    static var canvas: Color { tone(\.canvas) }
    static var chrome: Color { tone(\.chrome) }
    /// Groups and cards, and the connected screen.
    static var surface: Color { tone(\.surface) }
    /// Controls and selected rows.
    static var raised: Color { tone(\.raised) }
    static var text: Color { tone(\.text) }
    static var muted: Color { tone(\.muted) }
    static var faint: Color { tone(\.faint) }
    static var accent: Color { tone(\.accent) }
    static var onAccent: Color { tone(\.onAccent) }

    /// Behind a stream's picture: a step below the window on dark palettes, a dark slate on
    /// light ones, where a picture still wants a dark surround.
    static var screen: Color {
        let theme = Look.shared.theme
        return dynamic { dark in
            dark ? UIColor(hex: theme.tones(dark: true).canvas).towardBlack(0.3) : UIColor(hex: 0x1B1C20)
        }
    }

    /// Dividers and the edges of groups.
    static let hairline = pair(dark: UIColor(white: 1, alpha: 0.11), light: UIColor(white: 0, alpha: 0.09))
    /// The fill of a recessed well.
    static let recess = pair(dark: UIColor(white: 0, alpha: 0.18), light: UIColor(white: 0, alpha: 0.035))
    // Health, and nothing else. `poor` is also the ink of controls that stop or remove something.
    static let good = pair(dark: UIColor(hex: 0x6FDC9A), light: UIColor(hex: 0x1C9354))
    static let fair = pair(dark: UIColor(hex: 0xF2C46B), light: UIColor(hex: 0xB2750F))
    static let poor = pair(dark: UIColor(hex: 0xFF6B63), light: UIColor(hex: 0xD8413C))
    static let unknown = pair(dark: UIColor(hex: 0x8C95AB), light: UIColor(hex: 0x6B7385))
    /// Streams and sharing that are running. The same red as `poor`, so the app has one red.
    static let live = poor
    /// Private messages.
    static let `private` = pair(dark: UIColor(hex: 0xD2A8FF), light: UIColor(hex: 0x8A3FD1))

    /// A press or track overlay: white on dark palettes, black on light ones.
    static func wash(_ alpha: Double) -> Color {
        pair(dark: UIColor(white: 1, alpha: alpha), light: UIColor(white: 0, alpha: alpha))
    }

    /// A colour of its own for each server, the same every time: one of eight hues at one
    /// lightness, so none passes for a status colour (the desktop's `tile_colour`).
    static func tile(_ name: String) -> Color {
        var hash: UInt32 = 0x811C_9DC5
        for byte in name.utf8 {
            hash = (hash ^ UInt32(byte)) &* 0x0100_0193
        }
        let hues: [Double] = [20, 65, 110, 165, 210, 255, 300, 340]
        return oklch(0.55, 0.12, hues[Int(hash % UInt32(hues.count))])
    }

    private static func tone(_ key: KeyPath<Tones, UInt32>) -> Color {
        let theme = Look.shared.theme
        return dynamic { UIColor(hex: theme.tones(dark: $0)[keyPath: key]) }
    }

    private static func pair(dark: UIColor, light: UIColor) -> Color {
        dynamic { $0 ? dark : light }
    }

    private static func dynamic(_ make: @escaping (_ dark: Bool) -> UIColor) -> Color {
        Color(uiColor: UIColor { make($0.userInterfaceStyle != .light) })
    }

    private static func oklch(_ lightness: Double, _ chroma: Double, _ hue: Double) -> Color {
        let a = chroma * cos(hue * .pi / 180)
        let b = chroma * sin(hue * .pi / 180)
        let l = pow(lightness + 0.3963377774 * a + 0.2158037573 * b, 3)
        let m = pow(lightness - 0.1055613458 * a - 0.0638541728 * b, 3)
        let s = pow(lightness - 0.0894841775 * a - 1.2914855480 * b, 3)
        return Color(
            red: encoded(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
            green: encoded(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
            blue: encoded(-0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s)
        )
    }
}

/// Corner radii. The desktop's are tighter; a phone's controls are larger, and so are these.
enum Radius {
    static let card: CGFloat = 14
    static let control: CGFloat = 10
    static let row: CGFloat = 10
}

/// Linear light to sRGB.
private func encoded(_ linear: Double) -> Double {
    let value = min(1, max(0, linear))
    return value <= 0.0031308 ? value * 12.92 : 1.055 * pow(value, 1 / 2.4) - 0.055
}

private func linear(_ value: Double) -> Double {
    value <= 0.04045 ? value / 12.92 : pow((value + 0.055) / 1.055, 2.4)
}

extension UIColor {
    convenience init(hex: UInt32) {
        self.init(
            red: CGFloat((hex >> 16) & 0xFF) / 255,
            green: CGFloat((hex >> 8) & 0xFF) / 255,
            blue: CGFloat(hex & 0xFF) / 255,
            alpha: 1
        )
    }

    /// Mixed toward black in linear light, as the desktop mixes its colours.
    func towardBlack(_ amount: Double) -> UIColor {
        var (red, green, blue, alpha): (CGFloat, CGFloat, CGFloat, CGFloat) = (0, 0, 0, 0)
        getRed(&red, green: &green, blue: &blue, alpha: &alpha)
        let mix = { (channel: CGFloat) in CGFloat(encoded(linear(Double(channel)) * (1 - amount))) }
        return UIColor(red: mix(red), green: mix(green), blue: mix(blue), alpha: alpha)
    }
}
