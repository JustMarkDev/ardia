import Foundation

nonisolated public enum TabFileName {
  public static let longest = 128

  public static func make(_ tabID: String, extension ext: String) -> String? {
    guard !tabID.isEmpty, tabID.utf8.count <= longest,
      tabID.unicodeScalars.allSatisfy({ $0.isASCII && (CharacterSet.alphanumerics.contains($0) || $0 == "-" || $0 == "_") })
    else { return nil }
    return tabID + "." + ext
  }
}
