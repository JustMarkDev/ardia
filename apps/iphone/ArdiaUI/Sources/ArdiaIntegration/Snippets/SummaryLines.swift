import Foundation

public nonisolated enum SummaryLines {
  public static let lineLimit = 8

  public static func parse(_ text: String) -> [String] {
    let markers: Set<Character> = ["-", "*", "•", "–", "·"]
    return text.split(whereSeparator: \.isNewline)
      .map { line in
        var trimmed = line.trimmingCharacters(in: .whitespaces)[...]
        while let first = trimmed.first, markers.contains(first) || first == " " { trimmed = trimmed.dropFirst() }
        return String(trimmed).replacingOccurrences(of: "**", with: "")
      }
      .filter { !$0.isEmpty }
      .prefix(lineLimit)
      .map { $0 }
  }
}
