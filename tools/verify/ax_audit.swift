// Sound Zero — live VoiceOver/Accessibility audit of the menu-bar panel (Stage 4 proof).
// Run: `swift tools/verify/ax_audit.swift` (needs Accessibility permission and an unlocked screen).
//
// Opens the panel through the status item, expands every row ("Expand ...") and Settings so the
// hidden content is audited too, then walks the panel's AX tree and fails when an interactive
// control has no name VoiceOver can speak (AXDescription / AXTitle / a titled child), a slider
// has no value, or an element that can be pressed or adjusted has a role VoiceOver cannot
// announce. Everything it opened is closed again on exit.

import ApplicationServices
import CoreGraphics
import Foundation

let bundleID = "com.soundzero.app"
let interactive: Set<String> = [
    "AXButton", "AXCheckBox", "AXRadioButton", "AXSlider", "AXPopUpButton", "AXMenuButton",
    "AXTextField", "AXComboBox", "AXDisclosureTriangle", "AXIncrementor", "AXSwitch", "AXLink",
]
/// Actions that make an element a control (scrolling and window raising do not).
let operable: Set<String> = ["AXPress", "AXIncrement", "AXDecrement", "AXShowMenu", "AXConfirm", "AXPick"]

func attr(_ e: AXUIElement, _ name: String) -> AnyObject? {
    var v: AnyObject?
    return AXUIElementCopyAttributeValue(e, name as CFString, &v) == .success ? v : nil
}
func str(_ e: AXUIElement, _ name: String) -> String {
    (attr(e, name) as? String)?.trimmingCharacters(in: .whitespaces) ?? ""
}
func children(_ e: AXUIElement) -> [AXUIElement] { (attr(e, kAXChildrenAttribute) as? [AXUIElement]) ?? [] }
func press(_ e: AXUIElement) { AXUIElementPerformAction(e, kAXPressAction as CFString) }
func pause(_ s: Double) { RunLoop.current.run(until: Date().addingTimeInterval(s)) }

/// The name VoiceOver reads: description, title, or (for plain buttons) a static-text child.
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
    // The panel's tree links back to its AXApplication; stop there (and at absurd depths).
    if (role == "AXApplication" && !path.isEmpty) || path.count > 40 { return }
    let here = path + [role + (spokenName(e).isEmpty ? "" : "(\(spokenName(e)))")]
    visit(e, here)
    for c in children(e) { walk(c, here, visit) }
}

// A locked screen hands AX clients only the bare application element (no panel content).
if let session = CGSessionCopyCurrentDictionary() as? [String: Any],
   (session["CGSSessionScreenIsLocked"] as? Bool) == true {
    FileHandle.standardError.write("CANNOT AUDIT: the screen is locked; unlock it and rerun\n".data(using: .utf8)!)
    exit(2)
}
guard AXIsProcessTrusted() else {
    FileHandle.standardError.write("FAIL: this shell has no Accessibility permission\n".data(using: .utf8)!)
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
    FileHandle.standardError.write("FAIL: Sound Zero is not running\n".data(using: .utf8)!)
    exit(2)
}
let app = AXUIElementCreateApplication(pid)

func panelWindows() -> [AXUIElement] { (attr(app, kAXWindowsAttribute) as? [AXUIElement]) ?? [] }

// Open the panel from the status item (it is not in the normal window list).
guard let bar = attr(app, "AXExtrasMenuBar"), CFGetTypeID(bar) == AXUIElementGetTypeID(),
      let item = children(bar as! AXUIElement).first
else {
    FileHandle.standardError.write("FAIL: status item not found\n".data(using: .utf8)!)
    exit(2)
}
let wasOpen = !panelWindows().isEmpty
if !wasOpen { press(item); pause(1.0) }
guard !panelWindows().isEmpty else {
    FileHandle.standardError.write("FAIL: panel did not open\n".data(using: .utf8)!)
    exit(2)
}

// Expand everything that hides content, remembering what to close again.
var opened: [String] = []
func pressNamed(_ match: (String) -> Bool) {
    var pressed = Set<String>()
    var again = true
    while again {
        again = false
        for w in panelWindows() {
            walk(w, []) { e, _ in
                let n = spokenName(e)
                if !again, str(e, kAXRoleAttribute) == "AXButton", match(n), !pressed.contains(n) {
                    pressed.insert(n)
                    press(e)
                    opened.append(n)
                    again = true
                }
            }
            if again { pause(0.6); break }
        }
    }
}
pressNamed { $0.hasPrefix("Expand ") }
pressNamed { $0 == "Settings" }

var checked = 0
var problems: [String] = []
var seenNames: [String: Int] = [:]
for w in panelWindows() {
    walk(w, []) { e, path in
        let role = str(e, kAXRoleAttribute)
        var actionNames: CFArray?
        AXUIElementCopyActionNames(e, &actionNames)
        let actions = Set((actionNames as? [String]) ?? []).intersection(operable)
        // Judge by what an element does, not only its role: a custom control can be operable
        // under a role VoiceOver cannot announce (AXUnknown, AXGroup).
        guard interactive.contains(role) || !actions.isEmpty else { return }
        if (attr(e, "AXHidden") as? Bool) == true { return }
        checked += 1
        let name = spokenName(e)
        if !interactive.contains(role) {
            problems.append("operable \(role) '\(name)' (actions \(actions.sorted())) has no control role VoiceOver can announce")
        }
        if name.isEmpty {
            problems.append("unnamed \(role) at " + path.suffix(4).joined(separator: " > "))
        } else {
            seenNames[role + ":" + name, default: 0] += 1
        }
        if role == "AXSlider", attr(e, kAXValueAttribute) == nil {
            problems.append("slider '\(name)' has no AXValue")
        }
    }
}

// Close what we opened, in reverse, then the panel itself.
for n in opened.reversed() {
    let closeName = n.hasPrefix("Expand ") ? "Collapse " + n.dropFirst("Expand ".count) : n
    var done = false
    for w in panelWindows() where !done {
        walk(w, []) { e, _ in
            if !done, str(e, kAXRoleAttribute) == "AXButton",
               spokenName(e) == closeName || spokenName(e) == n {
                press(e); done = true
            }
        }
    }
    pause(0.4)
}
if !wasOpen { press(item); pause(0.5) }

guard checked > 0 else {
    FileHandle.standardError.write("CANNOT AUDIT: no controls reachable through AX (panel content not exposed)\n".data(using: .utf8)!)
    exit(2)
}
print("Audited \(checked) controls (opened: \(opened.joined(separator: ", ")))")
for (k, v) in seenNames.sorted(by: { $0.key < $1.key }) { print("  \(k)\(v > 1 ? " x\(v)" : "")") }
if problems.isEmpty {
    print("AX AUDIT PASSED: every control has a spoken name.")
    exit(0)
}
for p in problems { FileHandle.standardError.write("FAIL: \(p)\n".data(using: .utf8)!) }
exit(1)
