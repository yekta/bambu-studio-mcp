// Helper for driving the genuine signed Bambu Studio's cloud "Send" flow.
// Subcommands:
//   windows                 -> JSON list of on-screen Bambu Studio windows (id,pid,path,title,bounds)
//   click <x> <y>           -> post a left click at global screen coords
//   ocr <png> [x y w h]     -> on-device Vision OCR of a PNG (optionally a sub-rect), one line per text item
import Cocoa
import CoreGraphics
import Vision

func windows() {
    let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]]
    var out: [[String: Any]] = []
    for w in list {
        guard let owner = w[kCGWindowOwnerName as String] as? String, owner == "Bambu Studio",
              let id = w[kCGWindowNumber as String] as? Int,
              let pid = w[kCGWindowOwnerPID as String] as? Int,
              let layer = w[kCGWindowLayer as String] as? Int, layer == 0 || layer == 8,
              let b = w[kCGWindowBounds as String] as? [String: Double] else { continue }
        let path = NSRunningApplication(processIdentifier: pid_t(pid))?.bundleURL?.path ?? ""
        out.append([
            "id": id, "pid": pid, "path": path,
            "title": (w[kCGWindowName as String] as? String) ?? "", "layer": layer,
            "x": Int(b["X"]!), "y": Int(b["Y"]!), "w": Int(b["Width"]!), "h": Int(b["Height"]!),
        ])
    }
    let data = try! JSONSerialization.data(withJSONObject: out)
    print(String(data: data, encoding: .utf8)!)
}

func click(_ x: Double, _ y: Double) {
    let p = CGPoint(x: x, y: y)
    if let mv = CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .left) { mv.post(tap: .cghidEventTap) }
    usleep(120_000)
    if let dn = CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: p, mouseButton: .left) { dn.post(tap: .cghidEventTap) }
    usleep(60_000)
    if let up = CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: p, mouseButton: .left) { up.post(tap: .cghidEventTap) }
    print("clicked \(Int(x)) \(Int(y))")
}

func ocr(_ path: String, _ rect: CGRect?) {
    guard let img = NSImage(contentsOfFile: path),
          let cg = img.cgImage(forProposedRect: nil, context: nil, hints: nil) else { print(""); return }
    var cgImg = cg
    if let r = rect {
        if let crop = cg.cropping(to: r) { cgImg = crop }
    }
    let req = VNRecognizeTextRequest()
    req.recognitionLevel = .accurate
    req.usesLanguageCorrection = false
    let handler = VNImageRequestHandler(cgImage: cgImg, options: [:])
    try? handler.perform([req])
    for obs in (req.results ?? []) {
        if let top = obs.topCandidates(1).first { print(top.string) }
    }
}


// ---- Accessibility: list / press buttons of an app (works in the background, no mouse).
func axAttr(_ e: AXUIElement, _ a: String) -> AnyObject? {
    var v: AnyObject?
    return AXUIElementCopyAttributeValue(e, a as CFString, &v) == .success ? v : nil
}
func axFrame(_ e: AXUIElement) -> CGRect? {
    guard let pv = axAttr(e, kAXPositionAttribute), let sv = axAttr(e, kAXSizeAttribute) else { return nil }
    var p = CGPoint.zero, sz = CGSize.zero
    AXValueGetValue(pv as! AXValue, .cgPoint, &p); AXValueGetValue(sv as! AXValue, .cgSize, &sz)
    return CGRect(origin: p, size: sz)
}
func axWalk(_ e: AXUIElement, _ depth: Int, _ visit: (AXUIElement) -> Void) {
    if depth > 40 { return }
    visit(e)
    if let kids = axAttr(e, kAXChildrenAttribute) as? [AXUIElement] { for k in kids { axWalk(k, depth + 1, visit) } }
}
func axButtons(_ pid: Int32) -> [(AXUIElement, CGRect, Bool, String)] {
    let app = AXUIElementCreateApplication(pid)
    var out: [(AXUIElement, CGRect, Bool, String)] = []
    for w in (axAttr(app, kAXWindowsAttribute) as? [AXUIElement]) ?? [] {
        axWalk(w, 0) { e in
            if (axAttr(e, kAXRoleAttribute) as? String) == "AXButton", (axAttr(e, kAXSubroleAttribute) as? String) == nil, let f = axFrame(e) {
                let en = (axAttr(e, kAXEnabledAttribute) as? Bool) ?? false
                let t = (axAttr(e, kAXTitleAttribute) as? String) ?? (axAttr(e, kAXDescriptionAttribute) as? String) ?? ""
                out.append((e, f, en, t))
            }
        }
    }
    return out
}

let a = CommandLine.arguments
switch a.count >= 2 ? a[1] : "" {
case "windows": windows()
case "click" where a.count >= 4: click(Double(a[2])!, Double(a[3])!)
case "ocr" where a.count >= 3:
    let rect: CGRect? = a.count >= 7 ? CGRect(x: Double(a[3])!, y: Double(a[4])!, width: Double(a[5])!, height: Double(a[6])!) : nil
    ocr(a[2], rect)
case "axbuttons" where a.count >= 3:
    let arr = axButtons(Int32(a[2])!).map { ["x": Int($0.1.minX), "y": Int($0.1.minY), "w": Int($0.1.width), "h": Int($0.1.height), "enabled": $0.2, "title": $0.3] as [String: Any] }
    print(String(data: try! JSONSerialization.data(withJSONObject: arr), encoding: .utf8)!)
case "axpress" where a.count >= 5:
    let pt = CGPoint(x: Double(a[3])!, y: Double(a[4])!)
    if let b = axButtons(Int32(a[2])!).first(where: { $0.1.contains(pt) }) {
        let r = AXUIElementPerformAction(b.0, kAXPressAction as CFString)
        print(r == .success ? "pressed" : "press failed \(r.rawValue)")
    } else { print("no button at point"); exit(3) }
default:
    FileHandle.standardError.write("usage: bambu-gui windows|click X Y|ocr PNG [X Y W H]\n".data(using: .utf8)!)
    exit(2)
}
