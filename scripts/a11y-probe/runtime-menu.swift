import ApplicationServices
import Foundation
func attr(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success else { return nil }
    return value
}
guard AXIsProcessTrusted(), CommandLine.arguments.count > 2, let pid = Int32(CommandLine.arguments[1]) else {
    print("This probe requires Accessibility access, a menu helper PID and expected labels.")
    exit(2)
}
let app = AXUIElementCreateApplication(pid)
let labels = CommandLine.arguments.dropFirst(2)
let press = labels.first == "--press"
let expected = Set(press ? Array(labels.dropFirst()) : Array(labels))
guard !press || expected.count == 1 else { exit(2) }
func children(_ e: AXUIElement) -> [AXUIElement] { attr(e, "AXChildren") as? [AXUIElement] ?? [] }
if labels.first == "--button", let title = labels.dropFirst().first {
    func button(in element: AXUIElement) -> AXUIElement? {
        if attr(element, "AXRole") as? String == "AXButton", attr(element, "AXTitle") as? String == title { return element }
        for child in children(element) {
            if let found = button(in: child) { return found }
        }
        return nil
    }
    for _ in 0..<40 {
        for window in attr(app, "AXWindows") as? [AXUIElement] ?? [] {
            if let found = button(in: window), AXUIElementPerformAction(found, "AXPress" as CFString) == .success { exit(0) }
        }
        Thread.sleep(forTimeInterval: 0.1)
    }
    exit(1)
}
guard let raw = attr(app, "AXExtrasMenuBar") else { print("No status menu bar"); exit(2) }
let bar = raw as! AXUIElement
guard let item = children(bar).first else { print("No status item"); exit(2) }
// Opening a tracking menu may outlast the AX request even when the press succeeded.
AXUIElementSetMessagingTimeout(item, 0.5)
let clicked = AXUIElementPerformAction(item, "AXPress" as CFString)
guard clicked == .success || clicked == .cannotComplete else { print("Could not open menu: \(clicked.rawValue)"); exit(2) }
for _ in 0..<40 {
    if let menu = children(item).first {
        let titles = Set(children(menu).compactMap { attr($0, "AXTitle") as? String })
        if expected.isSubset(of: titles) {
            if press, let entry = children(menu).first(where: { expected.contains(attr($0, "AXTitle") as? String ?? "") }) {
                guard AXUIElementPerformAction(entry, "AXPress" as CFString) == .success else { exit(1) }
            } else {
                AXUIElementPerformAction(menu, "AXCancel" as CFString)
            }
            print(expected.sorted().joined(separator: ", "))
            exit(0)
        }
    }
    Thread.sleep(forTimeInterval: 0.1)
}
if let menu = children(item).first {
    print(children(menu).compactMap { attr($0, "AXTitle") as? String })
    AXUIElementPerformAction(menu, "AXCancel" as CFString)
}
exit(1)
