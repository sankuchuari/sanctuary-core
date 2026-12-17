import SwiftUI
import AppKit

/// Native AppKit viewport rendering headless Chromium JPEG stream and forwarding mouse/wheel/key/paste events.
struct ChromiumViewport: NSViewRepresentable {
    let image: NSImage?
    let onCommand: ([String: Any]) -> Void

    func makeNSView(context: Context) -> InteractiveChromiumNSView {
        let view = InteractiveChromiumNSView()
        view.onCommand = onCommand
        return view
    }

    func updateNSView(_ nsView: InteractiveChromiumNSView, context: Context) {
        nsView.onCommand = onCommand
        nsView.frameImage = image
    }
}

final class InteractiveChromiumNSView: NSView {
    var onCommand: (([String: Any]) -> Void)?
    var frameImage: NSImage? {
        didSet { needsDisplay = true }
    }

    private var trackingAreaRef: NSTrackingArea?
    private var lastMoveTime: CFAbsoluteTime = 0

    override var acceptsFirstResponder: Bool { true }
    override var isFlipped: Bool { true }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let t = trackingAreaRef { removeTrackingArea(t) }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseMoved, .activeInKeyWindow, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        trackingAreaRef = area
    }

    /// Aspect-fit drawing rect so coordinate mapping matches the visible screenshot precisely.
    private func imageDrawRect() -> CGRect {
        guard let img = frameImage, img.size.width > 0, img.size.height > 0, bounds.width > 0, bounds.height > 0 else {
            return bounds
        }
        let scale = min(bounds.width / img.size.width, bounds.height / img.size.height)
        let w = img.size.width * scale
        let h = img.size.height * scale
        return CGRect(x: (bounds.width - w) / 2, y: (bounds.height - h) / 2, width: w, height: h)
    }

    private func remotePoint(from event: NSEvent) -> (Int, Int)? {
        guard let img = frameImage else { return nil }
        let pt = convert(event.locationInWindow, from: nil)
        let dr = imageDrawRect()
        guard dr.width > 0, dr.height > 0 else { return nil }
        let rx = max(0, min(1, (pt.x - dr.origin.x) / dr.width))
        let ry = max(0, min(1, (pt.y - dr.origin.y) / dr.height))
        let natW = max(1, img.size.width)
        let natH = max(1, img.size.height)
        return (Int(rx * natW), Int(ry * natH))
    }

    override func draw(_ dirtyRect: NSRect) {
        NSColor(white: 0.05, alpha: 1.0).setFill()
        dirtyRect.fill()

        guard let img = frameImage else { return }
        let dr = imageDrawRect()
        img.draw(in: dr, from: .zero, operation: .sourceOver, fraction: 1.0, respectFlipped: true, hints: [.interpolation: NSImageInterpolation.medium])
    }

    override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        guard let (x, y) = remotePoint(from: event) else { return }
        onCommand?(["type": "mouse", "action": "down", "x": x, "y": y, "button": "left", "clickCount": event.clickCount])
    }

    override func mouseUp(with event: NSEvent) {
        guard let (x, y) = remotePoint(from: event) else { return }
        onCommand?(["type": "mouse", "action": "up", "x": x, "y": y, "button": "left", "clickCount": event.clickCount])
    }

    override func rightMouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        guard let (x, y) = remotePoint(from: event) else { return }
        onCommand?(["type": "mouse", "action": "down", "x": x, "y": y, "button": "right", "clickCount": event.clickCount])
    }

    override func rightMouseUp(with event: NSEvent) {
        guard let (x, y) = remotePoint(from: event) else { return }
        onCommand?(["type": "mouse", "action": "up", "x": x, "y": y, "button": "right", "clickCount": event.clickCount])
    }

    override func mouseMoved(with event: NSEvent) {
        let now = CFAbsoluteTimeGetCurrent()
        if now - lastMoveTime < 0.04 { return }
        lastMoveTime = now
        guard let (x, y) = remotePoint(from: event) else { return }
        onCommand?(["type": "mouse", "action": "move", "x": x, "y": y])
    }

    override func mouseDragged(with event: NSEvent) {
        let now = CFAbsoluteTimeGetCurrent()
        if now - lastMoveTime < 0.03 { return }
        lastMoveTime = now
        guard let (x, y) = remotePoint(from: event) else { return }
        onCommand?(["type": "mouse", "action": "move", "x": x, "y": y])
    }

    override func scrollWheel(with event: NSEvent) {
        guard let (x, y) = remotePoint(from: event) else { return }
        let dx = -event.scrollingDeltaX * (event.hasPreciseScrollingDeltas ? 1.5 : 16.0)
        let dy = -event.scrollingDeltaY * (event.hasPreciseScrollingDeltas ? 1.5 : 16.0)
        onCommand?(["type": "mouse", "action": "wheel", "x": x, "y": y, "deltaX": dx, "deltaY": dy])
    }

    private func mappedKey(for event: NSEvent) -> (String, String, Int) {
        switch event.keyCode {
        case 36: return ("Enter", "Enter", 13)
        case 48: return ("Tab", "Tab", 9)
        case 51: return ("Backspace", "Backspace", 8)
        case 53: return ("Escape", "Escape", 27)
        case 117: return ("Delete", "Delete", 46)
        case 123: return ("ArrowLeft", "ArrowLeft", 37)
        case 124: return ("ArrowRight", "ArrowRight", 39)
        case 125: return ("ArrowDown", "ArrowDown", 40)
        case 126: return ("ArrowUp", "ArrowUp", 38)
        default:
            let chars = event.characters ?? ""
            let vk = Int(chars.uppercased().utf16.first ?? 0)
            return (chars, "", vk)
        }
    }

    override func keyDown(with event: NSEvent) {
        // Cmd+V / Ctrl+V paste support
        if event.modifierFlags.contains(.command) && event.charactersIgnoringModifiers?.lowercased() == "v" {
            if let str = NSPasteboard.general.string(forType: .string), !str.isEmpty {
                onCommand?(["type": "insert_text", "text": str])
                return
            }
        }
        let (key, code, vk) = mappedKey(for: event)
        var mods = 0
        if event.modifierFlags.contains(.option) { mods |= 1 }
        if event.modifierFlags.contains(.control) { mods |= 2 }
        if event.modifierFlags.contains(.command) { mods |= 4 }
        if event.modifierFlags.contains(.shift) { mods |= 8 }
        let text = (!event.modifierFlags.contains(.command) && !event.modifierFlags.contains(.control) && (event.characters?.count == 1) && event.keyCode != 51 && event.keyCode != 53)
            ? (event.characters ?? "")
            : ""
        onCommand?([
            "type": "key",
            "action": "down",
            "key": key,
            "code": code,
            "text": text,
            "keyCode": vk,
            "modifiers": mods
        ])
    }

    override func keyUp(with event: NSEvent) {
        let (key, code, vk) = mappedKey(for: event)
        onCommand?([
            "type": "key",
            "action": "up",
            "key": key,
            "code": code,
            "keyCode": vk
        ])
    }
}
