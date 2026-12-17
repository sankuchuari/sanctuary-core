import SwiftUI
import AppKit

/// Material 3 (M3) Color Palette derived from Sanctuary's `--brand-hue: 95`.
struct M3Palette {
    let background: Color
    let surface: Color
    let surfaceContainerLow: Color
    let surfaceContainer: Color
    let surfaceContainerHigh: Color
    let primary: Color
    let onPrimary: Color
    let secondaryContainer: Color
    let onSecondaryContainer: Color
    let tertiaryContainer: Color
    let onTertiaryContainer: Color
    let onSurface: Color
    let onSurfaceVariant: Color
    let outline: Color
    let outlineVariant: Color
    let error: Color
    let onError: Color
    let errorContainer: Color
    let ok: Color
    let warn: Color

    static let hue: Double = 95.0 / 360.0

    static func color(h: Double, s: Double, l: Double) -> Color {
        // Convert HSL (0..1) to HSB (0..1)
        let brightness = l + s * min(l, 1 - l)
        let saturation = brightness == 0 ? 0 : 2 * (1 - l / brightness)
        return Color(hue: h, saturation: saturation, brightness: brightness)
    }

    static let dark = M3Palette(
        background: color(h: hue, s: 0.14, l: 0.08),
        surface: color(h: hue, s: 0.14, l: 0.12),
        surfaceContainerLow: color(h: hue, s: 0.14, l: 0.14),
        surfaceContainer: color(h: hue, s: 0.14, l: 0.17),
        surfaceContainerHigh: color(h: hue, s: 0.14, l: 0.21),
        primary: color(h: hue, s: 0.38, l: 0.74),
        onPrimary: color(h: hue, s: 0.42, l: 0.14),
        secondaryContainer: color(h: hue, s: 0.24, l: 0.24),
        onSecondaryContainer: color(h: hue, s: 0.36, l: 0.90),
        tertiaryContainer: color(h: (95.0 + 55.0) / 360.0, s: 0.32, l: 0.24),
        onTertiaryContainer: color(h: (95.0 + 55.0) / 360.0, s: 0.45, l: 0.88),
        onSurface: color(h: hue, s: 0.14, l: 0.90),
        onSurfaceVariant: color(h: hue, s: 0.12, l: 0.74),
        outline: color(h: hue, s: 0.10, l: 0.56),
        outlineVariant: color(h: hue, s: 0.14, l: 0.26),
        error: Color(red: 1.0, green: 0.706, blue: 0.671), // #FFB4AB
        onError: Color(red: 0.412, green: 0.0, blue: 0.020),
        errorContainer: Color(red: 0.38, green: 0.12, blue: 0.12),
        ok: Color(red: 0.55, green: 0.85, blue: 0.58),
        warn: Color(red: 0.98, green: 0.80, blue: 0.42)
    )

    static let light = M3Palette(
        background: color(h: hue, s: 0.20, l: 0.96),
        surface: Color.white,
        surfaceContainerLow: color(h: hue, s: 0.18, l: 0.94),
        surfaceContainer: color(h: hue, s: 0.18, l: 0.91),
        surfaceContainerHigh: color(h: hue, s: 0.16, l: 0.88),
        primary: color(h: hue, s: 0.22, l: 0.34),
        onPrimary: Color.white,
        secondaryContainer: color(h: hue, s: 0.34, l: 0.86),
        onSecondaryContainer: color(h: hue, s: 0.38, l: 0.12),
        tertiaryContainer: color(h: (95.0 + 55.0) / 360.0, s: 0.42, l: 0.85),
        onTertiaryContainer: color(h: (95.0 + 55.0) / 360.0, s: 0.55, l: 0.12),
        onSurface: color(h: hue, s: 0.14, l: 0.11),
        onSurfaceVariant: color(h: hue, s: 0.10, l: 0.28),
        outline: color(h: hue, s: 0.08, l: 0.46),
        outlineVariant: color(h: hue, s: 0.14, l: 0.78),
        error: Color(red: 0.729, green: 0.102, blue: 0.102), // #BA1A1A
        onError: Color.white,
        errorContainer: Color(red: 1.0, green: 0.855, blue: 0.839),
        ok: Color(red: 0.18, green: 0.52, blue: 0.25),
        warn: Color(red: 0.68, green: 0.44, blue: 0.04)
    )

    static func current(_ scheme: ColorScheme) -> M3Palette {
        scheme == .dark ? .dark : .light
    }
}

struct M3Card<Content: View>: View {
    @Environment(\.colorScheme) private var scheme
    var padding: CGFloat = 16
    var containerLevel: Int = 1 // 0 = low, 1 = standard, 2 = high
    @ViewBuilder var content: () -> Content

    var body: some View {
        let p = M3Palette.current(scheme)
        let bg = containerLevel == 0 ? p.surfaceContainerLow : (containerLevel == 2 ? p.surfaceContainerHigh : p.surfaceContainer)
        content()
            .padding(padding)
            .background(bg)
            .clipShape(RoundedRectangle(cornerRadius: 20, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 20, style: .continuous)
                    .stroke(p.outlineVariant.opacity(0.65), lineWidth: 1)
            )
    }
}

struct M3ButtonStyle: ButtonStyle {
    enum Variant { case filled, tonal, outlined, danger }
    var variant: Variant = .tonal
    var compact: Bool = false
    @Environment(\.colorScheme) private var scheme

    func makeBody(configuration: Configuration) -> some View {
        let p = M3Palette.current(scheme)
        let bg: Color
        let fg: Color
        let stroke: Color

        switch variant {
        case .filled:
            bg = p.primary
            fg = p.onPrimary
            stroke = .clear
        case .tonal:
            bg = p.secondaryContainer
            fg = p.onSecondaryContainer
            stroke = .clear
        case .outlined:
            bg = p.surfaceContainerLow
            fg = p.onSurface
            stroke = p.outlineVariant
        case .danger:
            bg = p.errorContainer
            fg = p.error
            stroke = p.error.opacity(0.28)
        }

        return configuration.label
            .font(.system(size: compact ? 12 : 13, weight: .semibold))
            .foregroundStyle(fg)
            .padding(.horizontal, compact ? 12 : 16)
            .padding(.vertical, compact ? 6 : 9)
            .background(bg.opacity(configuration.isPressed ? 0.78 : 1.0))
            .clipShape(Capsule())
            .overlay(Capsule().stroke(stroke, lineWidth: stroke == .clear ? 0 : 1))
            .scaleEffect(configuration.isPressed ? 0.98 : 1.0)
            .animation(.easeOut(duration: 0.12), value: configuration.isPressed)
    }
}

struct M3Chip: View {
    let title: String
    let selected: Bool
    let action: () -> Void
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let p = M3Palette.current(scheme)
        Button(action: action) {
            Text(title)
                .font(.system(size: 12, weight: selected ? .semibold : .medium))
                .foregroundStyle(selected ? p.onSecondaryContainer : p.onSurfaceVariant)
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .background(selected ? p.secondaryContainer : p.surfaceContainerLow)
                .clipShape(Capsule())
                .overlay(
                    Capsule()
                        .stroke(selected ? Color.clear : p.outlineVariant, lineWidth: 1)
                )
        }
        .buttonStyle(.plain)
    }
}

struct M3TextFieldStyle: TextFieldStyle {
    @Environment(\.colorScheme) private var scheme

    func _body(configuration: TextField<Self._Label>) -> some View {
        let p = M3Palette.current(scheme)
        configuration
            .textFieldStyle(.plain)
            .font(.system(size: 13))
            .foregroundStyle(p.onSurface)
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .background(p.surface)
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .stroke(p.outlineVariant, lineWidth: 1)
            )
    }
}

func formatBytes(_ bytes: Int64) -> String {
    if bytes < 1024 { return "\(bytes) B" }
    if bytes < 1024 * 1024 { return String(format: "%.1f KB", Double(bytes) / 1024.0) }
    if bytes < 1024 * 1024 * 1024 { return String(format: "%.2f MB", Double(bytes) / 1048576.0) }
    return String(format: "%.2f GB", Double(bytes) / 1073741824.0)
}

func formatUptime(_ seconds: Int64) -> String {
    let h = seconds / 3600
    let m = (seconds % 3600) / 60
    let s = seconds % 60
    return h > 0 ? "\(h)h \(m)m" : "\(m)m \(s)s"
}
