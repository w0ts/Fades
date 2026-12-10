// SPDX-License-Identifier: GPL-3.0-or-later
// Prints the window number of an on-screen window of a process, for
// `screencapture -o -l <number> picture.png` (one window, no shadow, no
// clicks): swift window_id.swift PID [TITLE]
// Without TITLE it prints the process's largest window (the main window);
// with TITLE the window of that title (for example "Preferences").
import CoreGraphics
import Foundation

let args = CommandLine.arguments
guard args.count >= 2, let pid = Int(args[1]) else {
    FileHandle.standardError.write("usage: swift window_id.swift PID [TITLE]\n".data(using: .utf8)!)
    exit(2)
}
let title = args.count >= 3 ? args[2] : nil
let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
let mine = list.filter { ($0[kCGWindowOwnerPID as String] as? Int) == pid }
func area(_ w: [String: Any]) -> Double {
    let b = w[kCGWindowBounds as String] as? [String: Double] ?? [:]
    return (b["Width"] ?? 0) * (b["Height"] ?? 0)
}
let chosen = title.map { t in mine.first { ($0[kCGWindowName as String] as? String) == t } }
    ?? mine.max { area($0) < area($1) }
guard let window = chosen, let number = window[kCGWindowNumber as String] as? Int else {
    FileHandle.standardError.write("no such window\n".data(using: .utf8)!)
    exit(1)
}
print(number)
