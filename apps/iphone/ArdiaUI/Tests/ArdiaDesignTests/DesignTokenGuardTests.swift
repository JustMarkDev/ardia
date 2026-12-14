import Foundation
import Testing

nonisolated struct DesignTokenGuardTests {
  static let rawColorAllowlist: Set<String> = [
    "ArdiaBrowsing/Reader/ReaderView.swift",
    "ArdiaDeck/Views/DeckCardFace.swift",
    "ArdiaOnboarding/Views/OnboardingInk.swift",
    "ArdiaSettings/Pages/AppearancePage.swift",
    "ArdiaSettings/Pages/ThemePage.swift",
  ]

  static let rawColorPattern = #"\b(?:Color\(red:|Color\(white:|RGB\(hex:|RGBA\(hex:)"#
  static let hardcodedRadiusPattern = #"cornerRadius:\s*(?:12|16|22|38)\b"#

  static func sourceFiles() throws -> [(relativePath: String, text: String)] {
    let sources = URL(fileURLWithPath: #filePath)
      .deletingLastPathComponent()
      .deletingLastPathComponent()
      .deletingLastPathComponent()
      .appendingPathComponent("Sources")
    let rootPath = sources.standardizedFileURL.path
    let prefix = rootPath.hasSuffix("/") ? rootPath : rootPath + "/"
    guard let enumerator = FileManager.default.enumerator(
      at: sources,
      includingPropertiesForKeys: [.isRegularFileKey]
    ) else {
      return []
    }
    var files: [(String, String)] = []
    for case let url as URL in enumerator {
      guard url.pathExtension == "swift" else { continue }
      let fullPath = url.standardizedFileURL.path
      guard fullPath.hasPrefix(prefix) else { continue }
      let relative = String(fullPath.dropFirst(prefix.count))
      if relative.hasPrefix("ArdiaDesign/") { continue }
      if relative.contains("/Demo/") || relative.contains("/Art/") { continue }
      let text = try String(contentsOf: url, encoding: .utf8)
      files.append((relative, text))
    }
    return files.sorted { $0.0 < $1.0 }
  }

  @Test func `no raw color literals outside ArdiaDesign`() throws {
    let files = try Self.sourceFiles()
    #expect(!files.isEmpty)
    var offenders: [String] = []
    for file in files where !Self.rawColorAllowlist.contains(file.relativePath) {
      if file.text.range(of: Self.rawColorPattern, options: .regularExpression) != nil {
        offenders.append(file.relativePath)
      }
    }
    #expect(offenders.isEmpty, "Unexpected raw color literals in: \(offenders.joined(separator: ", "))")
  }

  @Test func `no hardcoded token corner radii outside ArdiaDesign`() throws {
    let files = try Self.sourceFiles()
    #expect(!files.isEmpty)
    var offenders: [String] = []
    for file in files {
      if file.text.range(of: Self.hardcodedRadiusPattern, options: .regularExpression) != nil {
        offenders.append(file.relativePath)
      }
    }
    #expect(offenders.isEmpty, "Hardcoded token corner radii in: \(offenders.joined(separator: ", "))")
  }
}
