// Developer-only real pointer check for attention_preview --interactive --expanded.
// swift src-tauri/examples/attention_hover_check.swift <printed-window-number>
// No app data or screen pixels are read; pointer restoration is attempted and verified.
import Cocoa
import ApplicationServices

func windowBounds(_ id: CGWindowID) -> CGRect? {
    guard let rows = CGWindowListCopyWindowInfo(.optionIncludingWindow, id) as? [[String: Any]],
          let row = rows.first(where: { ($0[kCGWindowNumber as String] as? NSNumber)?.uint32Value == id }),
          let raw = row[kCGWindowBounds as String] as? [String: Any] else { return nil }
    return CGRect(dictionaryRepresentation: raw as CFDictionary)
}

func movePointer(_ point: CGPoint) -> Bool {
    guard CGWarpMouseCursorPosition(point) == .success,
          let event = CGEvent(mouseEventSource: nil, mouseType: .mouseMoved,
                              mouseCursorPosition: point, mouseButton: .left) else { return false }
    event.post(tap: .cghidEventTap)
    Thread.sleep(forTimeInterval: 0.4)
    guard let actual = CGEvent(source: nil)?.location else { return false }
    return abs(actual.x - point.x) < 1 && abs(actual.y - point.y) < 1
}

func verifyHover(_ id: CGWindowID) -> Bool {
    guard AXIsProcessTrusted() else {
        print("BLOCKED: pointer testing needs Accessibility access; this check never requests it.")
        return false
    }
    guard let initial = windowBounds(id), let original = CGEvent(source: nil)?.location else {
        print("FAIL: synthetic preview window or pointer unavailable")
        return false
    }
    var restored = false
    let matched: Bool = {
        defer { restored = movePointer(original) }
        print("Initial synthetic window bounds: \(initial)")
        let outside = CGPoint(x: initial.midX - 340, y: initial.minY + 240)
        guard movePointer(outside),
              movePointer(CGPoint(x: initial.midX, y: initial.minY + 12)),
              let entered = windowBounds(id),
              movePointer(outside), let exited = windowBounds(id),
              movePointer(CGPoint(x: exited.midX, y: exited.minY + 12)),
              let reentered = windowBounds(id) else { return false }
        print("Real tracking-area heights: entered=\(entered.height), exited=\(exited.height), reentered=\(reentered.height)")
        return entered.height == 208 && exited.height == 44 && reentered.height == 208
    }()
    if !restored { print("FAIL: original pointer restoration could not be verified") }
    return matched && restored
}

guard CommandLine.arguments.count == 2, let id = UInt32(CommandLine.arguments[1]), id > 0 else {
    print("Usage: swift attention_hover_check.swift <synthetic-preview-window-number>")
    exit(2)
}
let passed = verifyHover(id)
print(passed ? "Real native pointer hover: PASS (pointer restoration verified)" : "Real native pointer hover: FAIL/BLOCKED")
if !passed { exit(1) }
