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

    /// Redraws the icon only when the device changes; bypass greys icon and meter.
    func update(device: DeviceModel?, bypassed: Bool) {
        guard let button = item.button else { return }
        let wanted = DeviceIconPolicy.symbol(for: device)
        if wanted != symbol {
            symbol = wanted
            button.image = Self.image(symbol: wanted)
        }
        button.appearsDisabled = bypassed
        meter.dimmed = bypassed
        let name = device?.name ?? "no output device"
        let state = bypassed ? ", bypassed" : ""
        button.setAccessibilityLabel("Sound Zero, \(name)\(state)")
        button.toolTip = "Sound Zero · \(name)\(bypassed ? " · bypassed" : "")"
    }

    /// Main's peaks from the latest engine tick (dBFS).
    func ingest(left: Float, right: Float) {
        meter.ingest(left: left, right: right)
    }

    /// The SF Symbol aspect-fitted into a fixed box, plus the empty slot the meter covers, so the
    /// item keeps its width whichever device is plugged in.
    private static func image(symbol: String) -> NSImage {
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
            return true
        }
        img.isTemplate = true
        return img
    }
}

/// Two 3 pt bars, -60…0 dBFS, instant attack and a 26 dB/s release like the panel's meters. A
/// bar turns red for 1.5 s after a peak above 0 dBFS. Its display link runs only while a bar moves.
final class MenuBarMeterView: NSView {
    static let barWidth: CGFloat = 3
    static let barGap: CGFloat = 1
    static let width: CGFloat = barWidth * 2 + barGap
    static let height: CGFloat = 14
    private static let floorDb: Float = -60
    private static let releaseDbPerSec: Float = 26
    private static let clipHold: CFTimeInterval = 1.5

    var dimmed = false {
        didSet { if dimmed != oldValue { applyColors() } }
    }

    private let tracks = [CALayer(), CALayer()]
    private let fills = [CALayer(), CALayer()]
    private var levels: [Float] = [-120, -120]
    private var targets: [Float] = [-120, -120]
    private var clipUntil: [CFTimeInterval] = [0, 0]
    private var link: CADisplayLink?
    private var lastStep: CFTimeInterval = 0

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
        render()
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        applyColors()
    }

    /// Clicks go to the status button underneath (open/close the panel).
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    func ingest(left: Float, right: Float) {
        targets = [left, right]
        let now = CACurrentMediaTime()
        for i in 0..<2 where MenuBarMeterPolicy.isOverFullScale(targets[i]) {
            clipUntil[i] = now + Self.clipHold
        }
        // Instant attack here, so a rising level shows even before the link's next frame.
        for i in 0..<2 where targets[i] > levels[i] {
            levels[i] = targets[i]
        }
        render()
        if isMoving { startLink() }
    }

    private var isMoving: Bool {
        (0..<2).contains { levels[$0] > Self.floorDb || clipUntil[$0] > CACurrentMediaTime() }
    }

    private func startLink() {
        guard link == nil, window != nil else { return }
        let l = displayLink(target: self, selector: #selector(step(_:)))
        l.add(to: .main, forMode: .common)
        link = l
        lastStep = 0
    }

    @objc private func step(_ link: CADisplayLink) {
        let now = link.timestamp
        let dt = Float(lastStep == 0 ? 1.0 / 60 : min(0.1, now - lastStep))
        lastStep = now
        for i in 0..<2 {
            levels[i] = max(targets[i], levels[i] - Self.releaseDbPerSec * dt)
        }
        render()
        if !isMoving {
            link.invalidate()
            self.link = nil
        }
    }

    private func applyColors() {
        var track = CGColor.clear
        var fill = CGColor.clear
        effectiveAppearance.performAsCurrentDrawingAppearance {
            track = NSColor.labelColor.withAlphaComponent(0.18).cgColor
            fill = NSColor.labelColor.withAlphaComponent(dimmed ? 0.45 : 0.9).cgColor
        }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for t in tracks { t.backgroundColor = track }
        fillColor = fill
        CATransaction.commit()
        render()
    }

    private var fillColor = CGColor.clear

    private func render() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        let now = CACurrentMediaTime()
        let h = bounds.height
        for i in 0..<2 {
            let x = CGFloat(i) * (Self.barWidth + Self.barGap)
            tracks[i].frame = CGRect(x: x, y: 0, width: Self.barWidth, height: h)
            let fraction = CGFloat(max(0, min(1, (levels[i] - Self.floorDb) / -Self.floorDb)))
            fills[i].frame = CGRect(x: 0, y: 0, width: Self.barWidth, height: (fraction * h).rounded())
            fills[i].backgroundColor = clipUntil[i] > now && !dimmed
                ? NSColor.systemRed.cgColor : fillColor
        }
        CATransaction.commit()
    }
}
