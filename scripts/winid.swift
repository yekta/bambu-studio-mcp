// Prints the window ids (largest first) of on-screen windows owned by processes whose name matches argv[1].
import CoreGraphics
import Foundation
let name = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "bambu-studio"
let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]]
var out: [(Int, Double)] = []
for w in list {
    guard let owner = w[kCGWindowOwnerName as String] as? String, owner == name,
          let id = w[kCGWindowNumber as String] as? Int,
          let b = w[kCGWindowBounds as String] as? [String: Double] else { continue }
    out.append((id, (b["Width"] ?? 0) * (b["Height"] ?? 0)))
}
for (id, _) in out.sorted(by: { $0.1 > $1.1 }) { print(id) }
