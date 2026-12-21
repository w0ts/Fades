// Asks a running app to quit, as the Dock's Quit does: quit.swift PID
import AppKit
guard CommandLine.arguments.count > 1, let pid = Int32(CommandLine.arguments[1]) else { exit(1) }
_ = NSRunningApplication(processIdentifier: pid)?.terminate()
