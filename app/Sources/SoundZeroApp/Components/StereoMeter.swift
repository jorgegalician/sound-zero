import AppKit
import QuartzCore
import SwiftUI

/// Latest per-side peaks per input or output node. Plain storage, not `@Observable`: meters read it from
/// the display link, so a 20 Hz meter update never invalidates a SwiftUI view.
@MainActor
final class MeterFeed {
    struct Reading {
        var left: Float = -120
        var right: Float = -120
    }

    private(set) var readings: [String: Reading] = [:]

    func ingest(_ meters: [MeterModel], apps: [AppLevelModel]) {
        for m in meters {
            readings[m.id] = Reading(left: m.peak_left_dbfs, right: m.peak_right_dbfs)
        }
        for a in apps {
            readings[Self.appKey(a.id)] = Reading(left: a.peak_left_dbfs, right: a.peak_right_dbfs)
        }
    }

    static func appKey(_ appId: String) -> String { "app:\(appId)" }

    func reading(_ nodeId: String) -> Reading {
        readings[nodeId] ?? Reading()
    }
}

/// One display link for every meter, created on the panel's view so it follows that screen's
/// refresh rate. It exists only while the popover or floating window is on screen.
@MainActor
final class MeterClock: NSObject {
    static let shared = MeterClock()

    private var link: CADisplayLink?
    private var lastTimestamp: CFTimeInterval = 0
    private let meters = NSHashTable<MeterLayerView>.weakObjects()

    func start(on view: NSView) {
        guard link == nil else { return }
        let l = view.displayLink(target: self, selector: #selector(step(_:)))
        l.add(to: .main, forMode: .common)
        link = l
        lastTimestamp = 0
    }

    func stop() {
        link?.invalidate()
        link = nil
    }

    func register(_ meter: MeterLayerView) {
        meters.add(meter)
    }

    @objc private func step(_ link: CADisplayLink) {
        let now = link.timestamp
        let dt = lastTimestamp == 0 ? 1.0 / 60 : min(0.1, now - lastTimestamp)
        lastTimestamp = now
        let feed = SoundZeroStore.shared.meters
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for meter in meters.allObjects {
            meter.advance(feed: feed, dt: Float(dt), now: now)
        }
        CATransaction.commit()
    }
}

/// Vertical stereo peak meter drawn with Core Animation layers: a track, a gradient fill (light
/// grey → white → clip red at the top) revealed by a mask, and a peak-hold line per side.
final class MeterLayerView: NSView {
    var nodeId = ""
    var dimmed = false {
        didSet { if dimmed != oldValue { applyColors() } }
    }
    weak var customFeed: MeterFeed?

    private struct Side {
        let track = CALayer()
        let fill = CAGradientLayer()
        let mask = CALayer()
        let hold = CALayer()
        var level: Float = -120
        var holdDb: Float = -120
        var holdSince: CFTimeInterval = 0
    }

    private var sides = [Side(), Side()]
    private static let floorDb: Float = -60
    private static let releaseDbPerSec: Float = 26
    private static let holdSeconds: CFTimeInterval = 1.5
    private static let holdFallDbPerSec: Float = 14
    private static let gap: CGFloat = 2
    /// 5 pt bars in a row meter; narrower in the APPS list's 8 pt mini meter.
    private var barWidth: CGFloat { min(5, max(1, (bounds.width - Self.gap) / 2)) }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.masksToBounds = false
        for side in sides {
            side.track.cornerRadius = 1
            side.track.masksToBounds = true
            side.fill.mask = side.mask
            side.mask.backgroundColor = NSColor.white.cgColor
            side.track.addSublayer(side.fill)
            side.track.addSublayer(side.hold)
            layer?.addSublayer(side.track)
        }
        applyColors()
        MeterClock.shared.register(self)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override var isFlipped: Bool { false }

    /// Applies an immediate snapshot from `feed` (used for initial layout and offline renders).
    func snap(feed: MeterFeed) {
        let r = feed.reading(nodeId)
        for (i, target) in [r.left, r.right].enumerated() {
            sides[i].level = target
            sides[i].holdDb = target > Self.floorDb ? min(0, target + 3.5) : -120
        }
        render()
    }

    override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for (i, side) in sides.enumerated() {
            let x = CGFloat(i) * (barWidth + Self.gap)
            side.track.frame = CGRect(x: x, y: 0, width: barWidth, height: bounds.height)
            side.fill.frame = side.track.bounds
        }
        if let feed = customFeed {
            snap(feed: feed)
        } else {
            render()
        }
        CATransaction.commit()
    }

    private func applyColors() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for side in sides {
            side.track.backgroundColor = Palette.meterTrack.cgColor
            side.fill.colors = dimmed
                ? [Palette.meterFaint.cgColor, Palette.meterFaint.cgColor]
                : [Palette.meterLow.cgColor, Palette.meterMid.cgColor, Palette.meterClip.cgColor]
            side.fill.locations = dimmed ? [0, 1] : [0, 0.72, 1]
            side.fill.startPoint = CGPoint(x: 0.5, y: 0)
            side.fill.endPoint = CGPoint(x: 0.5, y: 1)
        }
        CATransaction.commit()
    }

    /// Instant attack, linear release; peak hold for 1.5 s, then falls.
    func advance(feed: MeterFeed, dt: Float, now: CFTimeInterval) {
        guard window != nil else { return }
        let r = (customFeed ?? feed).reading(nodeId)
        for (i, target) in [r.left, r.right].enumerated() {
            var s = sides[i]
            s.level = target >= s.level ? target : max(target, s.level - Self.releaseDbPerSec * dt)
            if s.level >= s.holdDb {
                s.holdDb = s.level
                s.holdSince = now
            } else if now - s.holdSince > Self.holdSeconds {
                s.holdDb = max(s.level, s.holdDb - Self.holdFallDbPerSec * dt)
            }
            sides[i] = s
        }
        render()
    }

    private func render() {
        let h = bounds.height
        for side in sides {
            let level = Self.fraction(side.level) * h
            side.mask.frame = CGRect(x: 0, y: 0, width: barWidth, height: level)
            let showHold = side.holdDb > Self.floorDb + 0.5
            side.hold.isHidden = !showHold
            let holdY = min(h - 1, Self.fraction(side.holdDb) * h)
            side.hold.frame = CGRect(x: 0, y: holdY, width: barWidth, height: 1)
            side.hold.backgroundColor = (side.holdDb >= -0.1 && !dimmed
                ? Palette.meterClip : Palette.meterHold).cgColor
        }
    }

    private static func fraction(_ db: Float) -> CGFloat {
        CGFloat(max(0, min(1, (db - floorDb) / -floorDb)))
    }

    func resetHold() {
        for i in sides.indices {
            sides[i].holdDb = -120
        }
        render()
    }

    override func mouseDown(with event: NSEvent) {
        resetHold()
    }

    /// Computed on demand for VoiceOver, never per frame.
    override func accessibilityValue() -> Any? {
        let fmt = { (db: Float) in db <= Self.floorDb ? "silent" : String(format: "%.0f dB", db) }
        return "Left \(fmt(sides[0].level)), right \(fmt(sides[1].level))"
    }
}

/// SwiftUI wrapper: `nodeId` picks the input or output; `dimmed` greys it for bypass.
struct StereoMeter: NSViewRepresentable {
    let nodeId: String
    let dimmed: Bool
    var label = "Output"
    var feed: MeterFeed? = nil

    func makeNSView(context: Context) -> MeterLayerView {
        let v = MeterLayerView(frame: .zero)
        v.toolTip = "Peak meter · click to reset the peak hold"
        configure(v)
        return v
    }

    func updateNSView(_ v: MeterLayerView, context: Context) {
        configure(v)
    }

    private func configure(_ v: MeterLayerView) {
        v.nodeId = nodeId
        v.dimmed = dimmed
        v.customFeed = feed
        if let feed { v.snap(feed: feed) }
        v.setAccessibilityElement(true)
        v.setAccessibilityRole(.levelIndicator)
        v.setAccessibilityLabel("\(label) stereo peak meter")
        v.setAccessibilityIdentifier(AccessibilityID.meter(nodeId))
    }
}
