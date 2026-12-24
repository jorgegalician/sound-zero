import AppKit
import QuartzCore

/// The status item's content: the active output device as an SF Symbol (template image, so the
/// menu bar tints it) and, to its right, a two-bar stereo peak meter of Main after its chain.
/// The meter is layers on a subview of the status button: a level update moves two masks and
/// never re-renders an image.
@MainActor
final class MenuBarStatus {
    private static let iconBox = NSSize(width: 20, height: 16)
    private static let gap: CGFloat = 3
    private static let padding: CGFloat = 5

    private let item: NSStatusItem
    private let meter = MenuBarMeterView(frame: .zero)
    private var symbol = ""
    private var crossedOut = false

    init(item: NSStatusItem) {
        self.item = item
        item.length = Self.iconBox.width + Self.gap + MenuBarMeterView.width + 2 * Self.padding
        guard let button = item.button else { return }
        button.imagePosition = .imageOnly
        button.addSubview(meter)
        button.postsFrameChangedNotifications = true
        NotificationCenter.default.addObserver(
            forName: NSView.frameDidChangeNotification, object: button, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.placeMeter() }
        }
        placeMeter()
    }

    /// The composed image (icon box + empty meter slot) is centred in the button; the meter
    /// covers that slot. Re-run when the bar resizes the button (its height differs per display).
    private func placeMeter() {
        guard let button = item.button else { return }
        let slot = Self.iconBox.width + Self.gap + MenuBarMeterView.width
        let width = button.bounds.width > 0 ? button.bounds.width : item.length
        let height = button.bounds.height > 0 ? button.bounds.height : NSStatusBar.system.thickness
        meter.frame = NSRect(
            x: ((width - slot) / 2).rounded() + Self.iconBox.width + Self.gap,
            y: ((height - MenuBarMeterView.height) / 2).rounded(),
            width: MenuBarMeterView.width, height: MenuBarMeterView.height
        )
    }

    /// Redraws the icon only when the device or mute changes. Mute crosses the icon out and greys
    /// the meter, which still shows the signal nobody hears; bypass greys both.
    func update(device: DeviceModel?, muted: Bool, bypassed: Bool) {
        guard let button = item.button else { return }
        let wanted = DeviceIconPolicy.symbol(for: device)
        if wanted != symbol || muted != crossedOut {
            symbol = wanted
            crossedOut = muted
            button.image = Self.image(symbol: wanted, crossedOut: muted)
        }
        button.appearsDisabled = bypassed
        meter.dimmed = bypassed || muted
        let name = device?.name ?? "no output device"
        let states = (muted ? ["muted"] : []) + (bypassed ? ["bypassed"] : [])
        button.setAccessibilityLabel((["Sound Zero", name] + states).joined(separator: ", "))
        button.toolTip = (["Sound Zero", name] + states).joined(separator: " · ")
    }

    /// Main's peaks from the latest engine tick (dBFS).
    func ingest(left: Float, right: Float) {
        meter.ingest(left: left, right: right)
    }

    /// The SF Symbol aspect-fitted into a fixed box, plus the empty slot the meter covers, so the
    /// item keeps its width whichever device is plugged in. The slash is drawn here because most
    /// device symbols (AirPods, Mac mini) have no `.slash` variant.
    static func image(symbol: String, crossedOut: Bool) -> NSImage {
        let config = NSImage.SymbolConfiguration(pointSize: 14, weight: .regular)
        let glyph = (NSImage(systemSymbolName: symbol, accessibilityDescription: nil)
            ?? NSImage(systemSymbolName: DeviceIconPolicy.fallback, accessibilityDescription: nil))?
            .withSymbolConfiguration(config)
        let size = NSSize(width: iconBox.width + gap + MenuBarMeterView.width, height: iconBox.height)
        let img = NSImage(size: size, flipped: false) { _ in
            guard let glyph else { return true }
            let s = glyph.size
            let scale = min(1, iconBox.width / s.width, iconBox.height / s.height)
            let w = s.width * scale, h = s.height * scale
            glyph.draw(in: NSRect(x: (iconBox.width - w) / 2, y: (iconBox.height - h) / 2, width: w, height: h))
            if crossedOut { drawSlash() }
            return true
        }
        img.isTemplate = true
        return img
    }

    /// A diagonal bar over the icon box, inside a wider cleared one that separates it from the glyph.
    private static func drawSlash() {
        let line = NSBezierPath()
        line.move(to: NSPoint(x: 3, y: iconBox.height - 1))
        line.line(to: NSPoint(x: iconBox.width - 3, y: 1))
        line.lineCapStyle = .round
        NSColor.black.set()
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current?.compositingOperation = .destinationOut
        line.lineWidth = 4.5
        line.stroke()
        NSGraphicsContext.restoreGraphicsState()
        line.lineWidth = 1.6
        line.stroke()
    }
}

/// Two 3 pt bars that show `MenuBarMeterPolicy`. Layers change only when a bar moves by a whole
/// point or changes colour, because every commit wakes the window server (D39).
final class MenuBarMeterView: NSView {
    static let barWidth: CGFloat = 3
    static let barGap: CGFloat = 1
    static let width: CGFloat = barWidth * 2 + barGap
    static let height = CGFloat(MenuBarMeterPolicy.height)

    var dimmed = false {
        didSet { if dimmed != oldValue { applyColors() } }
    }

    private let tracks = [CALayer(), CALayer()]
    private let fills = [CALayer(), CALayer()]
    private var policy = MenuBarMeterPolicy()
    private var bars = [MenuBarMeterPolicy.Bar(), MenuBarMeterPolicy.Bar()]
    private var fillColor = CGColor.clear

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        for i in 0..<2 {
            tracks[i].cornerRadius = 1
            tracks[i].masksToBounds = true
            tracks[i].addSublayer(fills[i])
            layer?.addSublayer(tracks[i])
        }
        setAccessibilityElement(false)
        applyColors()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override func layout() {
        super.layout()
        withoutAnimation {
            for i in 0..<2 {
                let x = CGFloat(i) * (Self.barWidth + Self.barGap)
                tracks[i].frame = CGRect(x: x, y: 0, width: Self.barWidth, height: bounds.height)
            }
        }
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        applyColors()
    }

    /// Clicks go to the status button underneath (open/close the panel).
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    func ingest(left: Float, right: Float) {
        let next = policy.bars(peaks: [left, right], now: CACurrentMediaTime())
        guard next != bars else { return }
        bars = next
        withoutAnimation { drawBars() }
    }

    private func applyColors() {
        var track = CGColor.clear
        effectiveAppearance.performAsCurrentDrawingAppearance {
            track = NSColor.labelColor.withAlphaComponent(0.18).cgColor
            fillColor = NSColor.labelColor.withAlphaComponent(dimmed ? 0.45 : 0.9).cgColor
        }
        withoutAnimation {
            for t in tracks { t.backgroundColor = track }
            drawBars()
        }
    }

    private func drawBars() {
        for i in 0..<2 {
            fills[i].frame = CGRect(x: 0, y: 0, width: Self.barWidth, height: CGFloat(bars[i].points))
            fills[i].backgroundColor = bars[i].clipped && !dimmed ? NSColor.systemRed.cgColor : fillColor
        }
    }

    private func withoutAnimation(_ change: () -> Void) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        change()
        CATransaction.commit()
    }
}
