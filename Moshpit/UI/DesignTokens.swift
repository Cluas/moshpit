import SwiftUI
import UIKit

/// Moshpit's visual tokens.
///
/// Direction: "Signal Room" — a graphite-black iOS shell with citron focus,
/// blue transport signal, ember attention, and compact mechanical surfaces.
enum Ink {
    // MARK: - Core Palette
    // Accent, accentPressed, and the two base surface tones come from the
    // active AppTheme (Settings → Appearance) so switching themes recolors
    // every existing call site below without touching them individually.
    // Used sparingly (one primary action or active-state signal per screen)
    // rather than as a base UI color — per HIG "apply color sparingly...
    // reserve for elements that truly benefit from emphasis."
    static var accent: Color { AppThemeCatalog.current.accent }        // primary action / focus
    static var accentPressed: Color { AppThemeCatalog.current.accentPressed }
    static let signal = Color(light: Color(hex: "2F6FEB"), dark: Color(hex: "7AA7FF"))
    static let success = Color(light: Color(hex: "1F9D55"), dark: Color(hex: "4CC38A"))
    static let warn = Color(light: Color(hex: "D97706"), dark: Color(hex: "FFB35C"))
    /// `warn` as words and icons: matches `warning-text` in both appearances.
    static let warnText = Color(light: Color(hex: "935200"), dark: Color(hex: "FFC27A"))
    /// The accent as words (a bar's buttons): darkened on light surfaces and
    /// lightened on dark surfaces until it reads at 4.5:1 on every surface it
    /// sits on, matching `ui/src/ui/tokens.rs`'s `primary-text`.
    static var accentText: Color {
        let accent = UIColor(AppThemeCatalog.current.accent)
        return Color(uiColor: UIColor(
            light: InkContrast.readable(accent),
            dark: InkContrast.readableDark(accent)))
    }
    static let danger = Color(light: Color(hex: "D93A3F"), dark: Color(hex: "E5484D"))
    static let mosh = signal

    // MARK: - Surfaces
    static var screenBG: Color { AppThemeCatalog.current.screenBG }
    static var terminalBG: Color { AppThemeCatalog.current.terminalBG }
    /// Behind an NSH page: the tokens' `background`, the paper in the light
    /// appearance (R18) and the theme's screen in the dark one.
    static var pageBG: Color { Color(light: Color(hex: "F3F2EE"), dark: screenBG) }
    static let terminalGrid = Color(
        light: Color(hex: "16171B").opacity(0.06),
        dark: Color(hex: "26303C").opacity(0.24))
    // A remote preview's ground, which follows the appearance (R18).
    static let modalBG = Color(light: Color(hex: "FFFFFF"), dark: Color(hex: "0C0E12"))
    // A form row's fill: matches `card` in both appearances.
    static let group = Color(light: Color(hex: "FFFFFF"), dark: Color(hex: "13161C"))
    static let groupRaised = Color(light: Color(hex: "ECEBE6"), dark: Color(hex: "1B1E25"))
    static let sheet = Color(light: Color(hex: "F3F2EE").opacity(0.98), dark: Color(hex: "10131A").opacity(0.98))
    static let hairline = Color(light: Color(hex: "16171B").opacity(0.10), dark: Color.white.opacity(0.09))

    // MARK: - Text
    // Matches `foreground`, `muted-foreground` and `subtle-foreground` in both appearances.
    static let primary = Color(uiColor: InkUI.primary)
    static let secondary = Color(uiColor: InkUI.secondary)
    static let tertiary = Color(light: Color(hex: "8C8A83"), dark: Color(hex: "77736A"))
    static let meta = Color(light: Color(hex: "5E5C56"), dark: Color(hex: "A7A398"))
    // Section headers are structural chrome, not emphasis — HIG favors
    // spacing/tone over color for grouping. Neutral, not accent-tinted.
    static let sectionTitle = Color(light: Color(hex: "5E5C56"), dark: Color(hex: "A7A398"))
    static let placeholder = Color(light: Color(hex: "8C8A83"), dark: Color(hex: "77736A"))

    // MARK: - Segmented controls
    // Every segmented control's track and pill (`Chrome.installAppearance`):
    // matches `muted` and `thumb` in both appearances.
    static let segTrack = Color(uiColor: InkUI.segTrack)
    static let segActive = Color(uiColor: InkUI.segActive)
}

/// The adaptive inks UIKit draws with (`Chrome.installAppearance`), as
/// `UIColor`s whose provider picks the side: `Ink`'s are made from these.
enum InkUI {
    static let primary = UIColor(light: UIColor(Color(hex: "16171B")),
                                 dark: UIColor(Color(hex: "F2EFE8")))
    static let secondary = UIColor(light: UIColor(Color(hex: "5E5C56")),
                                   dark: UIColor(Color(hex: "A7A398")))
    static let segTrack = UIColor(light: UIColor(Color(hex: "EAE7E0")),
                                  dark: UIColor(Color(hex: "080A0E").opacity(0.92)))
    static let segActive = UIColor(light: UIColor(Color(hex: "FFFFFF")),
                                   dark: UIColor(Color(hex: "2D3342")))
}

extension Color {
    /// `light` where it is drawn in the light appearance and `dark` everywhere
    /// else, resolved by the trait where it is drawn (R18). A SwiftUI page
    /// still forced dark (a fallback on the dark-only palette) draws `dark`,
    /// as it did.
    init(light: Color, dark: Color) {
        self.init(uiColor: UIColor(light: UIColor(light), dark: UIColor(dark)))
    }
}

extension UIColor {
    /// `light` in the light appearance, `dark` in every other.
    convenience init(light: UIColor, dark: UIColor) {
        self.init { $0.userInterfaceStyle == .light ? light : dark }
    }
}

/// The tokens' rule for the accent as words in the light appearance
/// (`ui/src/ui/tokens.rs`'s `readable_on`), for the SwiftUI pages that draw
/// it: its lightness lowered by the least that reads at 4.5:1 on the page,
/// a card and the accent's wash on both, its hue and saturation kept.
enum InkContrast {
    /// The light page and card (`background`, `card`).
    static let page: (Double, Double, Double) = (0xF3 / 255, 0xF2 / 255, 0xEE / 255)
    static let card: (Double, Double, Double) = (1, 1, 1)

    /// `accent`, readable on the light surfaces.
    static func readable(_ accent: UIColor) -> UIColor {
        var (r, g, b, a): (CGFloat, CGFloat, CGFloat, CGFloat) = (0, 0, 0, 0)
        accent.getRed(&r, green: &g, blue: &b, alpha: &a)
        let rgb = (Double(r), Double(g), Double(b))
        // The accent's wash (12%) over each surface, as `primary-soft`.
        let wash = { (s: (Double, Double, Double)) in
            (s.0 + (rgb.0 - s.0) * 0.12, s.1 + (rgb.1 - s.1) * 0.12, s.2 + (rgb.2 - s.2) * 0.12)
        }
        let surfaces = [page, card, wash(card), wash(page)]
        var (h, sat, l) = hsl(rgb)
        for _ in 0...200 {
            let color = fromHSL(h, sat, l)
            if surfaces.allSatisfy({ contrast(color, $0) >= 4.5 }) {
                return UIColor(red: color.0, green: color.1, blue: color.2, alpha: 1)
            }
            l = max(0, l - 0.005)
        }
        let color = fromHSL(h, sat, l)
        return UIColor(red: color.0, green: color.1, blue: color.2, alpha: 1)
    }

    /// `accent`, readable on the dark surfaces (`background`, `card`, `popover`
    /// and the accent's 16% wash on the card and popover), matching
    /// `ui/src/ui/tokens.rs`'s dark `primary-text`.
    static func readableDark(_ accent: UIColor) -> UIColor {
        var (r, g, b, a): (CGFloat, CGFloat, CGFloat, CGFloat) = (0, 0, 0, 0)
        accent.getRed(&r, green: &g, blue: &b, alpha: &a)
        let clamp = { (v: CGFloat) in min(1, max(0, Double(v))) }
        let rgb = (clamp(r), clamp(g), clamp(b))
        let screen: (Double, Double, Double) = (0x06 / 255, 0x07 / 255, 0x0A / 255)
        let darkCard: (Double, Double, Double) = (0x13 / 255, 0x16 / 255, 0x1C / 255)
        let darkPopover: (Double, Double, Double) = (0x1B / 255, 0x1E / 255, 0x25 / 255)
        let wash = { (s: (Double, Double, Double)) in
            (s.0 + (rgb.0 - s.0) * 0.16, s.1 + (rgb.1 - s.1) * 0.16, s.2 + (rgb.2 - s.2) * 0.16)
        }
        return readable(accent, on: [screen, darkCard, darkPopover, wash(darkCard), wash(darkPopover)], dark: true)
    }

    /// UIKit's alert platter, light and dark: the system's grouped
    /// backgrounds its glass sits between (opaque stand-ins).
    static let alertLight: [(Double, Double, Double)] = [(1, 1, 1), (0xF2 / 255, 0xF2 / 255, 0xF7 / 255)]
    static let alertDark: [(Double, Double, Double)] = [
        (0x1C / 255, 0x1C / 255, 0x1E / 255), (0x2C / 255, 0x2C / 255, 0x2E / 255),
        (0x3A / 255, 0x3A / 255, 0x3C / 255),
    ]

    /// `accent` moved in lightness (lighter for `dark` surfaces, darker for
    /// light ones), its hue and saturation kept, by the least that reads at
    /// 4.5:1 on every one of `surfaces`: the tokens' `readable_on`, the rule
    /// every NSH page's `primary-text` is made by.
    static func readable(_ accent: UIColor, on surfaces: [(Double, Double, Double)], dark: Bool) -> UIColor {
        var (r, g, b, a): (CGFloat, CGFloat, CGFloat, CGFloat) = (0, 0, 0, 0)
        accent.getRed(&r, green: &g, blue: &b, alpha: &a)
        let clamp = { (v: CGFloat) in min(1, max(0, Double(v))) }
        var (h, sat, l) = hsl((clamp(r), clamp(g), clamp(b)))
        for _ in 0...200 {
            let color = fromHSL(h, sat, l)
            if surfaces.allSatisfy({ contrast(color, $0) >= 4.5 }) {
                return UIColor(red: color.0, green: color.1, blue: color.2, alpha: 1)
            }
            l = min(1, max(0, l + (dark ? 0.005 : -0.005)))
        }
        return dark ? .white : .black
    }

    /// The tint of a `UIAlertController` with no preferred action: its
    /// default actions' words, drawn on the alert's platter, `accent`
    /// readable on it in either appearance.
    static func alertTint(_ accent: UIColor) -> UIColor {
        UIColor(light: readable(accent, on: alertLight, dark: false),
                dark: readable(accent, on: alertDark, dark: true))
    }

    /// WCAG's relative luminance.
    static func luminance(_ c: (Double, Double, Double)) -> Double {
        func channel(_ v: Double) -> Double { v <= 0.040_45 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4) }
        return 0.2126 * channel(c.0) + 0.7152 * channel(c.1) + 0.0722 * channel(c.2)
    }

    /// WCAG's contrast ratio of two opaque colours.
    static func contrast(_ a: (Double, Double, Double), _ b: (Double, Double, Double)) -> Double {
        let (la, lb) = (luminance(a), luminance(b))
        return (max(la, lb) + 0.05) / (min(la, lb) + 0.05)
    }

    static func hsl(_ c: (Double, Double, Double)) -> (Double, Double, Double) {
        let (maxV, minV) = (max(c.0, c.1, c.2), min(c.0, c.1, c.2))
        let l = (maxV + minV) / 2
        guard maxV != minV else { return (0, 0, l) }
        let d = maxV - minV
        let s = l > 0.5 ? d / (2 - maxV - minV) : d / (maxV + minV)
        var h: Double
        switch maxV {
        case c.0: h = (c.1 - c.2) / d + (c.1 < c.2 ? 6 : 0)
        case c.1: h = (c.2 - c.0) / d + 2
        default: h = (c.0 - c.1) / d + 4
        }
        h /= 6
        return (h, s, l)
    }

    static func fromHSL(_ h: Double, _ s: Double, _ l: Double) -> (Double, Double, Double) {
        guard s > 0 else { return (l, l, l) }
        func hue(_ p: Double, _ q: Double, _ t0: Double) -> Double {
            var t = t0
            if t < 0 { t += 1 }
            if t > 1 { t -= 1 }
            if t < 1 / 6 { return p + (q - p) * 6 * t }
            if t < 1 / 2 { return q }
            if t < 2 / 3 { return p + (q - p) * (2 / 3 - t) * 6 }
            return p
        }
        let q = l < 0.5 ? l * (1 + s) : l + s - l * s
        let p = 2 * l - q
        return (hue(p, q, h + 1 / 3), hue(p, q, h), hue(p, q, h - 1 / 3))
    }
}
