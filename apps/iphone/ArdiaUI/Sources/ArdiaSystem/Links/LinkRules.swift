import Foundation

public nonisolated enum LinkRules {
  public static let longestLink = 32 * 1024
  public static let longestQuery = 2048
  public static let longestID = 128
  public static let longestTitle = 300

  public static func isCleanID(_ id: String) -> Bool {
    !id.isEmpty && id.utf8.count <= longestID
      && id.unicodeScalars.allSatisfy { $0.isASCII && ($0.properties.isAlphabetic || ("0"..."9").contains($0) || $0 == "-") }
  }

  public static func flatQuery(_ raw: String) -> String {
    var flat = ""
    var count = 0
    for character in raw {
      let replaced: Character = character.unicodeScalars.contains(where: isLineBreakOrControl) ? " " : character
      let width = replaced.utf16.count
      guard count + width <= longestQuery else { break }
      flat.append(replaced)
      count += width
    }
    return flat.trimmingCharacters(in: .whitespaces)
  }

  public static func label(_ text: String, limit: Int) -> String {
    let visible = text.unicodeScalars.filter { !isLineBreakOrControl($0) && !isBidiControl($0) }
    let joined = String(String.UnicodeScalarView(visible)).trimmingCharacters(in: .whitespacesAndNewlines)
    return String(joined.prefix(limit))
  }

  public static func title(_ text: String) -> String {
    label(text, limit: longestTitle)
  }

  static func isLineBreakOrControl(_ scalar: Unicode.Scalar) -> Bool {
    switch scalar.properties.generalCategory {
    case .control, .lineSeparator, .paragraphSeparator: true
    default: false
    }
  }

  static func isBidiControl(_ scalar: Unicode.Scalar) -> Bool {
    switch scalar.value {
    case 0x061C, 0x200E, 0x200F, 0x202A...0x202E, 0x2066...0x2069: true
    default: false
    }
  }
}
