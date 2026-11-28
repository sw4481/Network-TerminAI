// Developer-only AX driver. Only the exact child PID + debug executable may be operated.
// No pointer movement, screenshots, permission prompt, production app control, or raw AX output.
import Cocoa
import ApplicationServices

func emit(_ value: [String: Any]) {
    let data = try! JSONSerialization.data(withJSONObject: value, options: [.sortedKeys])
    print(String(data: data, encoding: .utf8)!)
}
func attribute(_ element: AXUIElement, _ name: CFString) -> CFTypeRef? {
    var value: CFTypeRef?
    return AXUIElementCopyAttributeValue(element, name, &value) == .success ? value : nil
}
func text(_ element: AXUIElement, _ name: CFString) -> String {
    attribute(element, name) as? String ?? ""
}
func elements(_ element: AXUIElement, _ name: CFString) -> [AXUIElement] {
    attribute(element, name) as? [AXUIElement] ?? []
}
func findOpen(_ root: AXUIElement, depth: Int = 0, budget: inout Int) -> AXUIElement? {
    guard depth < 24, budget > 0 else { return nil }
    budget -= 1
    if text(root, kAXRoleAttribute as CFString) == (kAXButtonRole as String),
       text(root, kAXTitleAttribute as CFString).hasPrefix("Open ") { return root }
    for child in elements(root, kAXChildrenAttribute as CFString) {
        if let button = findOpen(child, depth: depth + 1, budget: &budget) { return button }
    }
    return nil
}
let args = CommandLine.arguments
let trusted = AXIsProcessTrusted() // Never requests or changes global permission.
if args.count == 2 && args[1] == "frontmost" {
    emit(["ok": trusted, "pid": NSWorkspace.shared.frontmostApplication?.processIdentifier ?? 0])
    exit(trusted ? 0 : 2)
}
guard trusted, args.count >= 4, let pid = Int32(args[2]), pid > 0, pid != 48736,
      let app = NSRunningApplication(processIdentifier: pid), let executable = app.executableURL,
      executable.resolvingSymlinksInPath().path == URL(fileURLWithPath: args[3]).resolvingSymlinksInPath().path,
      !executable.path.hasPrefix("/Applications/") else { emit(["ok": false]); exit(2) }
let command = args[1]
if command == "restore" {
    // Restore only when the test app still owns focus. Never activate the protected production PID.
    let original = args.count == 5 ? Int32(args[4]) : nil
    var restored = false
    if NSWorkspace.shared.frontmostApplication?.processIdentifier == pid,
       let original = original, original > 0, original != pid, original != 48736,
       let previous = NSRunningApplication(processIdentifier: original) {
        restored = previous.activate(options: [])
    }
    emit(["ok": true, "restored": restored]); exit(0)
}
let root = AXUIElementCreateApplication(pid)
AXUIElementSetMessagingTimeout(root, 1.0)
let windows = elements(root, kAXWindowsAttribute as CFString)
let panel = windows.first { text($0, kAXTitleAttribute as CFString) == "TerminAI Attention" }
let main = windows.first { text($0, kAXTitleAttribute as CFString) != "TerminAI Attention"
    && text($0, kAXSubroleAttribute as CFString) == (kAXStandardWindowSubrole as String) }
if command == "minimize" {
    let ok = main.map { AXUIElementSetAttributeValue($0, kAXMinimizedAttribute as CFString, kCFBooleanTrue) == .success } ?? false
    emit(["ok": ok]); exit(ok ? 0 : 1)
}
if command == "open" {
    var budget = 1000
    let button = panel.flatMap { findOpen($0, budget: &budget) }
    let ok = button.map { AXUIElementPerformAction($0, kAXPressAction as CFString) == .success } ?? false
    emit(["ok": ok]); exit(ok ? 0 : 1)
}
guard command == "probe" else { emit(["ok": false]); exit(2) }
let minimized = main.flatMap { attribute($0, kAXMinimizedAttribute as CFString) as? Bool }
let rows = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as? [[String: Any]] ?? []
let onScreen = rows.contains { ($0[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value == pid
    && ($0[kCGWindowLayer as String] as? NSNumber)?.intValue == 3 }
emit(["ok": main != nil, "main_minimized": minimized ?? false,
      "panel_exists": panel != nil, "panel_on_screen": onScreen, "app_active": app.isActive])
