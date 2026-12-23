#!/usr/bin/env swift
// Generates a clean, macOS HIG-compliant Sound Zero AppIcon.iconset (16..1024 px).
import AppKit
import Foundation

let args = CommandLine.arguments
guard args.count >= 2 else {
    fputs("Usage: gen-icon.swift <output.iconset>\n", stderr)
    exit(1)
}
let outDir = URL(fileURLWithPath: args[1], isDirectory: true)
try FileManager.default.createDirectory(at: outDir, withIntermediateDirectories: true)

let specs: [(String, Int)] = [
    ("icon_16x16.png", 16),
    ("icon_16x16@2x.png", 32),
    ("icon_32x32.png", 32),
    ("icon_32x32@2x.png", 64),
    ("icon_128x128.png", 128),
    ("icon_128x128@2x.png", 256),
    ("icon_256x256.png", 256),
    ("icon_256x256@2x.png", 512),
    ("icon_512x512.png", 512),
    ("icon_512x512@2x.png", 1024),
]

func renderIcon(px: Int) -> Data? {
    let s = CGFloat(px)
    guard let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px,
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
        colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
    ) else { return nil }

    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    guard let ctx = NSGraphicsContext.current?.cgContext else { return nil }

    // macOS HIG rounded-rect canvas (10% inset, ~22% corner radius)
    let inset = s * 0.08
    let rect = CGRect(x: inset, y: inset, width: s - 2 * inset, height: s - 2 * inset)
    let radius = rect.width * 0.225
    let bgPath = CGPath(roundedRect: rect, cornerWidth: radius, cornerHeight: radius, transform: nil)

    ctx.saveGState()
    ctx.addPath(bgPath)
    ctx.clip()
    let cs = CGColorSpaceCreateDeviceRGB()
    let gradColors = [
        CGColor(red: 0.09, green: 0.11, blue: 0.16, alpha: 1.0),
        CGColor(red: 0.16, green: 0.20, blue: 0.28, alpha: 1.0),
    ] as CFArray
    if let grad = CGGradient(colorsSpace: cs, colors: gradColors, locations: [0.0, 1.0]) {
        ctx.drawLinearGradient(
            grad,
            start: CGPoint(x: rect.minX, y: rect.minY),
            end: CGPoint(x: rect.maxX, y: rect.maxY),
            options: []
        )
    }
    ctx.restoreGState()

    // Subtle crisp inner highlight border
    ctx.addPath(bgPath)
    ctx.setStrokeColor(CGColor(red: 1, green: 1, blue: 1, alpha: 0.14))
    ctx.setLineWidth(max(1, s * 0.014))
    ctx.strokePath()

    // Minimalist symmetric waveform bars + zero-latency center dot
    let barHeights: [CGFloat] = [0.18, 0.36, 0.56, 0.36, 0.18]
    let barCount = CGFloat(barHeights.count)
    let barW = rect.width * 0.082
    let gap = rect.width * 0.058
    let totalW = barCount * barW + (barCount - 1) * gap
    let startX = rect.midX - totalW / 2.0

    for (idx, frac) in barHeights.enumerated() {
        let h = rect.height * frac
        let x = startX + CGFloat(idx) * (barW + gap)
        let y = rect.midY - h / 2.0
        let barRect = CGRect(x: x, y: y, width: barW, height: h)
        let path = CGPath(
            roundedRect: barRect, cornerWidth: barW / 2.0, cornerHeight: barW / 2.0, transform: nil
        )
        ctx.addPath(path)
        if idx == 2 {
            ctx.setFillColor(CGColor(red: 0.24, green: 0.84, blue: 0.56, alpha: 1.0))
        } else {
            ctx.setFillColor(CGColor(red: 0.94, green: 0.96, blue: 1.0, alpha: 0.92))
        }
        ctx.fillPath()
    }

    NSGraphicsContext.restoreGraphicsState()
    return rep.representation(using: .png, properties: [:])
}

for (name, px) in specs {
    if let data = renderIcon(px: px) {
        try data.write(to: outDir.appendingPathComponent(name))
    }
}
