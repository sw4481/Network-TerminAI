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
       (text(root, kAXTitleAttribute as CFString) == "Open" || text(root, kAXTitleAttribute as CFString).hasPrefix("Open ")) { return root }
    for child in elements(root, kAXChildrenAttribute as CFString) {
        if let button = findOpen(child, depth: depth + 1, budget: &budget) { return button }
    }
    return nil
}
func positivePID(_ value: String) -> Int32? {
    guard !value.isEmpty, value.utf8.allSatisfy({ $0 >= 48 && $0 <= 57 }),
          let pid = Int32(value), pid > 0 else { return nil }
    return pid
}
func pidList(_ value: String) -> Set<Int32>? {
    if value.isEmpty { return [] }
    let parts = value.split(separator: ",", omittingEmptySubsequences: false)
    let pids = parts.compactMap { positivePID(String($0)) }
    guard pids.count == parts.count, Set(pids).count == pids.count else { return nil }
    return Set(pids)
}
struct TargetArguments {
    let pid: Int32
    let existing: Set<Int32>
    let protected: Set<Int32>
    let original: Int32?
}
func targetArguments(_ args: [String]) -> TargetArguments? {
    guard args.count >= 2, ["probe", "open", "minimize", "restore"].contains(args[1]),
          args.count == (args[1] == "restore" ? 7 : 6),
          let pid = positivePID(args[2]), args[3].hasPrefix("/"),
          let existing = pidList(args[4]), !existing.isEmpty, !existing.contains(pid),
          let protected = pidList(args[5]), protected.isSubset(of: existing) else { return nil }
    let original = args[1] == "restore" ? positivePID(args[6]) : nil
    if args[1] == "restore" && (original == nil || !existing.contains(original!)) { return nil }
    return TargetArguments(pid: pid, existing: existing, protected: protected, original: original)
}
let args = CommandLine.arguments
if args.count == 2 && args[1] == "--self-test" {
    let valid = ["driver", "probe", "300", "/debug/TerminAI", "100,200", "200"]
    precondition(targetArguments(valid)?.pid == 300)
    for (index, value) in [(2, "100"), (2, "0"), (2, "+300"), (2, "2147483648"),
                           (3, "relative"), (4, ""), (4, "100,"), (4, "100,100"),
                           (4, "true"), (5, "400"), (5, "200,,") ] {
        var invalid = valid; invalid[index] = value
        precondition(targetArguments(invalid) == nil)
    }
    precondition(targetArguments(Array(valid.dropLast())) == nil)
    precondition(targetArguments(valid + ["extra"]) == nil)
    precondition(targetArguments(["driver", "unknown"] + Array(valid.dropFirst(2))) == nil)
    precondition(targetArguments(["driver", "restore"] + Array(valid.dropFirst(2)) + ["100"])?.original == 100)
    precondition(targetArguments(["driver", "restore"] + Array(valid.dropFirst(2)) + ["400"]) == nil)
    emit(["ok": true]); exit(0)
}
let trusted = AXIsProcessTrusted() // Never requests or changes global permission.
if args.count == 2 && args[1] == "frontmost" {
    let applications = NSWorkspace.shared.runningApplications
    let existing = Set(applications.map { $0.processIdentifier }.filter { $0 > 0 })
    let protected = Set(applications.filter { $0.executableURL?.lastPathComponent == "TerminAI" }
        .map { $0.processIdentifier }).intersection(existing)
    let original = NSWorkspace.shared.frontmostApplication?.processIdentifier ?? 0
    let ok = trusted && original > 0 && existing.contains(original)
    emit(["ok": ok, "pid": original, "existing_pids": existing.sorted(), "protected_pids": protected.sorted()])
    exit(ok ? 0 : 2)
}
guard trusted, let target = targetArguments(args),
      let app = NSRunningApplication(processIdentifier: target.pid), let executable = app.executableURL,
      executable.resolvingSymlinksInPath().path == URL(fileURLWithPath: args[3]).resolvingSymlinksInPath().path,
      !executable.path.hasPrefix("/Applications/"),
      !executable.resolvingSymlinksInPath().path.hasPrefix("/Applications/") else { emit(["ok": false]); exit(2) }
let pid = target.pid
let command = args[1]
if command == "restore" {
    // Restore only the pre-launch owner while our child still owns focus, never an existing TerminAI.
    var restored = false
    if NSWorkspace.shared.frontmostApplication?.processIdentifier == pid,
       let original = target.original, original != pid, !target.protected.contains(original),
       let previous = NSRunningApplication(processIdentifier: original),
       let previousExecutable = previous.executableURL,
       previousExecutable.lastPathComponent != "TerminAI",
       previousExecutable.resolvingSymlinksInPath().lastPathComponent != "TerminAI" {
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
