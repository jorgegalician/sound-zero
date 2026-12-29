// Sound Zero — live VoiceOver/Accessibility audit of the Rack + Matrix menu-bar panel.
// Run: `swift tools/verify/live/ax_audit.swift` (needs Accessibility permission and an unlocked screen).
//
// Opens the panel through the status item, visits Rack (including Main drawer & System disclosure),
// Matrix, the Preset picker menu, Manage presets, and Settings, and verifies:
//   1. Every required screen and stable AXIdentifier was actually reached (a nonzero count alone
//      cannot hide a missing screen).
//   2. Every interactive/operable control has an announceable role, a spoken name, and (for sliders)
//      a readable AXValue.
//   3. No forbidden legacy buttons ("Done", "I/O & FX") appear on any screen.
// Restores the initial view and panel open/closed state on exit.

import ApplicationServices
import CoreGraphics
import Foundation

let interactive: Set<String> = [
    "AXButton", "AXCheckBox", "AXRadioButton", "AXSlider", "AXPopUpButton", "AXMenuButton",
    "AXTextField", "AXComboBox", "AXDisclosureTriangle", "AXIncrementor", "AXSwitch", "AXLink",
]
let operable: Set<String> = ["AXPress", "AXIncrement", "AXDecrement", "AXShowMenu", "AXConfirm", "AXPick"]

func attr(_ e: AXUIElement, _ name: String) -> AnyObject? {
    var v: AnyObject?
    return AXUIElementCopyAttributeValue(e, name as CFString, &v) == .success ? v : nil
}
func str(_ e: AXUIElement, _ name: String) -> String {
    (attr(e, name) as? String)?.trimmingCharacters(in: .whitespaces) ?? ""
}
func axId(_ e: AXUIElement) -> String { str(e, kAXIdentifierAttribute) }
func children(_ e: AXUIElement) -> [AXUIElement] { (attr(e, kAXChildrenAttribute) as? [AXUIElement]) ?? [] }
func press(_ e: AXUIElement) { AXUIElementPerformAction(e, kAXPressAction as CFString) }
func pause(_ s: Double) { RunLoop.current.run(until: Date().addingTimeInterval(s)) }

func spokenName(_ e: AXUIElement) -> String {
    for a in [kAXDescriptionAttribute, kAXTitleAttribute, "AXLabel"] {
        let s = str(e, a)
        if !s.isEmpty { return s }
    }
    if let t = attr(e, kAXTitleUIElementAttribute), CFGetTypeID(t) == AXUIElementGetTypeID() {
        let s = str(t as! AXUIElement, kAXValueAttribute)
        if !s.isEmpty { return s }
    }
    for c in children(e) where str(c, kAXRoleAttribute) == "AXStaticText" {
        let s = str(c, kAXValueAttribute)
        if !s.isEmpty { return s }
    }
    return ""
}

func walk(_ e: AXUIElement, _ path: [String], _ visit: (AXUIElement, [String]) -> Void) {
    let role = str(e, kAXRoleAttribute)
    if (role == "AXApplication" && !path.isEmpty) || path.count > 40 { return }
    let id = axId(e)
    let label = spokenName(e)
    let tag = role + (id.isEmpty ? (label.isEmpty ? "" : "(\(label))") : "#\(id)")
    let here = path + [tag]
    visit(e, here)
    for c in children(e) { walk(c, here, visit) }
}

if let session = CGSessionCopyCurrentDictionary() as? [String: Any],
   (session["CGSSessionScreenIsLocked"] as? Bool) == true {
    FileHandle.standardError.write("BLOCKED: the screen is locked; unlock it and rerun\n".data(using: .utf8)!)
    exit(2)
}
guard AXIsProcessTrusted() else {
    FileHandle.standardError.write("BLOCKED: this shell has no Accessibility permission\n".data(using: .utf8)!)
    exit(2)
}

let pidOut = Pipe()
let pgrep = Process()
pgrep.executableURL = URL(fileURLWithPath: "/usr/bin/pgrep")
pgrep.arguments = ["-x", "SoundZero"]
pgrep.standardOutput = pidOut
try pgrep.run()
pgrep.waitUntilExit()
guard let pidStr = String(data: pidOut.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8)?
    .split(separator: "\n").first, let pid = pid_t(pidStr)
else {
    FileHandle.standardError.write("BLOCKED: Sound Zero is not running\n".data(using: .utf8)!)
    exit(2)
}
let app = AXUIElementCreateApplication(pid)

func panelWindows() -> [AXUIElement] { (attr(app, kAXWindowsAttribute) as? [AXUIElement]) ?? [] }

func findById(_ id: String) -> AXUIElement? {
    var found: AXUIElement?
    for w in panelWindows() where found == nil {
        walk(w, []) { e, _ in
            if found == nil, axId(e) == id { found = e }
        }
    }
    return found
}

@discardableResult
func pressId(_ id: String, wait: Double = 0.45) -> Bool {
    guard let el = findById(id) else { return false }
    press(el)
    pause(wait)
    return true
}

guard let bar = attr(app, "AXExtrasMenuBar"), CFGetTypeID(bar) == AXUIElementGetTypeID(),
      let item = children(bar as! AXUIElement).first
else {
    FileHandle.standardError.write("BLOCKED: status item not found\n".data(using: .utf8)!)
    exit(2)
}
let wasOpen = !panelWindows().isEmpty
if !wasOpen { press(item); pause(0.9) }
guard !panelWindows().isEmpty else {
    FileHandle.standardError.write("FAIL: panel did not open\n".data(using: .utf8)!)
    exit(1)
}

var problems: [String] = []
var seenIds = Set<String>()
var screensVisited: [String] = []
var totalChecked = 0

func auditCurrentScreen(_ screenName: String, requiredIds: [String]) {
    var localIds = Set<String>()
    for w in panelWindows() {
        walk(w, []) { e, path in
            let id = axId(e)
            if !id.isEmpty {
                localIds.insert(id)
                seenIds.insert(id)
            }
            let role = str(e, kAXRoleAttribute)
            var actionNames: CFArray?
            AXUIElementCopyActionNames(e, &actionNames)
            let actions = Set((actionNames as? [String]) ?? []).intersection(operable)
            guard interactive.contains(role) || !actions.isEmpty else { return }
            if (attr(e, "AXHidden") as? Bool) == true { return }
            totalChecked += 1
            let name = spokenName(e)
            if !interactive.contains(role) {
                problems.append("[\(screenName)] operable \(role) '\(name)' (\(id)) has non-interactive role")
            }
            if name.isEmpty {
                problems.append("[\(screenName)] unnamed \(role) at " + path.suffix(4).joined(separator: " > "))
            }
            if role == "AXSlider", attr(e, kAXValueAttribute) == nil {
                problems.append("[\(screenName)] slider '\(name)' (\(id)) has no AXValue")
            }
            if role == "AXButton", name == "Done" || name == "I/O & FX" {
                problems.append("[\(screenName)] forbidden legacy button '\(name)' present")
            }
        }
    }
    let missing = requiredIds.filter { !localIds.contains($0) }
    if missing.isEmpty {
        screensVisited.append(screenName)
    } else {
        problems.append("[\(screenName)] missing required identifiers: \(missing.joined(separator: ", "))")
    }
}

// 1. Rack view + Main drawer
_ = pressId("sz.header.view.rack")
var openedMain = false
if findById("sz.chain.primary.add") == nil {
    openedMain = pressId("sz.rack.row.primary.toggle")
}
auditCurrentScreen("rack", requiredIds: [
    "sz.header.pin", "sz.header.view.rack", "sz.header.view.matrix", "sz.header.settings",
    "sz.rack.row.primary.toggle", "sz.rack.system.toggle",
    "sz.footer.preset", "sz.footer.bypass",
])
if openedMain { _ = pressId("sz.rack.row.primary.toggle") }

// 2. Matrix view
if pressId("sz.header.view.matrix") {
    auditCurrentScreen("matrix", requiredIds: [
        "sz.matrix.device", "sz.matrix.col.primary", "sz.matrix.cell.primary.system",
        "sz.monitor.primary.stereo",
    ])
} else {
    problems.append("[matrix] could not click sz.header.view.matrix")
}

// 3. Preset picker + Manage presets
if pressId("sz.footer.preset") {
    auditCurrentScreen("picker", requiredIds: ["sz.preset.menu.default", "sz.preset.menu.manage"])
    if pressId("sz.preset.menu.manage") {
        auditCurrentScreen("presets", requiredIds: ["sz.presets.newname", "sz.presets.saveas"])
    } else {
        problems.append("[presets] could not click sz.preset.menu.manage")
    }
} else {
    problems.append("[picker] could not click sz.footer.preset")
}

// 4. Settings
if pressId("sz.header.settings") {
    auditCurrentScreen("settings", requiredIds: [
        "sz.settings.buffer", "sz.settings.login", "sz.settings.driver",
        "sz.settings.export", "sz.settings.uninstall", "sz.settings.quit",
    ])
} else {
    problems.append("[settings] could not click sz.header.settings")
}

// Close Settings, and restore Rack & panel visibility. An unpinned panel hides when Settings opens.
for w in panelWindows() {
    if let close = attr(w, kAXCloseButtonAttribute), CFGetTypeID(close) == AXUIElementGetTypeID() {
        press(close as! AXUIElement)
        pause(0.5)
    }
}
_ = pressId("sz.header.view.rack")
if panelWindows().isEmpty == wasOpen { press(item); pause(0.5) }

guard totalChecked > 0 else {
    FileHandle.standardError.write("BLOCKED: no controls reachable through AX\n".data(using: .utf8)!)
    exit(2)
}

print("Audited \(totalChecked) controls across screens: \(screensVisited.joined(separator: ", "))")
print("Unique AXIdentifiers observed: \(seenIds.count)")
if problems.isEmpty {
    print("AX AUDIT PASSED: all screens reached, every control has a spoken name and valid role.")
    exit(0)
}
for p in problems { FileHandle.standardError.write("FAIL: \(p)\n".data(using: .utf8)!) }
exit(1)
