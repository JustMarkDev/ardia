import Foundation

public nonisolated enum ShareTargets {
  public static let searchThreshold = 8
  public static let titleNameLimit = 24
  public static let offlineAfterMs: Int64 = 24 * 3_600_000

  public static func macs(in snapshot: SystemSnapshot) -> [SystemMac] {
    guard snapshot.isSyncEnabled else { return [] }
    return snapshot.macs.filter { !snapshot.spaces(receivedBy: $0.id).isEmpty || snapshot.spaces.isEmpty }
  }

  public static func preferredMac(in macs: [SystemMac], recents: ShareRecents) -> SystemMac? {
    macs.first { $0.id == recents.macId } ?? macs.first
  }

  public static func spaces(for mac: SystemMac, in snapshot: SystemSnapshot, recents: ShareRecents) -> [SystemSpace] {
    let received = snapshot.spaces(receivedBy: mac.id)
    let position = Dictionary(received.enumerated().map { ($1.id, $0) }, uniquingKeysWith: { first, _ in first })
    return received.sorted { left, right in
      let leftRank = recents.rank(of: left.id, on: mac.id) ?? Int.max
      let rightRank = recents.rank(of: right.id, on: mac.id) ?? Int.max
      if leftRank != rightRank { return leftRank < rightRank }
      if left.isSelected != right.isSelected { return left.isSelected }
      return position[left.id, default: 0] < position[right.id, default: 0]
    }
  }

  public static func filter(_ spaces: [SystemSpace], query: String) -> [SystemSpace] {
    let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !trimmed.isEmpty else { return spaces }
    return spaces.filter { $0.name.localizedStandardContains(trimmed) }
  }

  public static func isOffline(_ mac: SystemMac, nowMs: Int64) -> Bool {
    guard let lastSeen = mac.lastSeenMs else { return false }
    return nowMs - lastSeen > offlineAfterMs
  }

  public static func titleName(_ name: String, limit: Int = titleNameLimit) -> String {
    guard name.count > limit, limit > 1 else { return name }
    let kept = limit - 1
    return String(name.prefix(kept - kept / 2)) + "\u{2026}" + String(name.suffix(kept / 2))
  }

  public static func initial(of name: String) -> String? {
    name.trimmingCharacters(in: .whitespacesAndNewlines).first { $0.isLetter || $0.isNumber }.map { String($0).uppercased() }
  }
}
