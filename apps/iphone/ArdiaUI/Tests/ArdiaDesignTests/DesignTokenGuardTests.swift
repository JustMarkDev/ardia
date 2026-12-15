import Foundation
import Testing

nonisolated struct DesignTokenGuardTests {
  static let rawColorPattern = #"\b(?:Color\(red:|Color\(white:|Color\.adaptive\(|RGB\(hex:|RGBA\(hex:|RGBA\(red:)"#
  static let hardcodedRadiusPattern = #"cornerRadius:\s*(?:6|12|16|22|38)\b"#
  static let rawTypographyPattern = #"\.system\(\s*size:\s*[0-9]"#
  static let handBuiltControlPattern = #"\.onTapGesture\b|\.buttonStyle\(\s*\.(?:plain|borderless)\s*\)|PlainButtonStyle\(\)|BorderlessButtonStyle\(\)"#

  static let legacyRawTypography: [String: Int] = [
    "ArdiaBrowsing/Overlays/MiniPlayer.swift": 1,
    "ArdiaBrowsing/Reader/ReaderView.swift": 1,
    "ArdiaDeck/Views/DeckBottomBar.swift": 3,
    "ArdiaDeck/Views/DeckCardHeader.swift": 2,
    "ArdiaDeck/Views/DeckHeaderRow.swift": 2,
    "ArdiaLibrary/Views/SpacesSheet.swift": 1,
    "ArdiaOnboarding/Steps/DefaultBrowserStepIcon.swift": 2,
    "ArdiaPageMenu/Views/NavCapsule.swift": 1,
    "ArdiaPageMenu/Views/PageMenuTiles.swift": 1,
    "ArdiaSearch/Field/IncognitoToggle.swift": 1,
    "ArdiaSearch/Rows/SearchPinsRow.swift": 1,
    "ArdiaSearch/Stage/SearchLeaves.swift": 1,
    "ArdiaSearch/Stage/SearchStage.swift": 1,
    "ArdiaSettings/Pages/AppearancePage.swift": 5,
    "ArdiaSettings/Pages/SyncPages.swift": 1,
    "ArdiaSettings/Pages/ThemePage.swift": 1,
    "ArdiaShell/Root/Placeholders.swift": 3,
    "ArdiaStart/StartBar.swift": 2,
    "ArdiaSystem/Debug/DemoFavicon.swift": 1,
    "ArdiaSystem/ShareViews/ShareSpaceMark.swift": 4,
    "ArdiaSystem/Widgets/LockScreenViews.swift": 2,
    "ArdiaSystem/Widgets/MacTabRow.swift": 1,
    "ArdiaSystem/Widgets/SearchWidgetContent.swift": 3,
    "ArdiaWeb/Overlays/SummaryStage.swift": 1,
  ]

  static let legacyHandBuiltControls: [String: Int] = [
    "ArdiaBrowsing/Bar/PageBar.swift": 2,
    "ArdiaDeck/Views/DeckSurface.swift": 1,
    "ArdiaLibrary/Views/DownloadsList.swift": 2,
    "ArdiaPageMenu/Views/NavCapsule.swift": 1,
    "ArdiaSearch/Field/IncognitoToggle.swift": 1,
    "ArdiaSearch/Rows/SearchPinsRow.swift": 1,
    "ArdiaSearch/Stage/SearchLeaves.swift": 1,
    "ArdiaSearch/Stage/SearchStage.swift": 1,
    "ArdiaSettings/Pages/SyncPages.swift": 1,
    "ArdiaSettings/Pages/ThemePage.swift": 1,
    "ArdiaShell/Root/Placeholders.swift": 1,
    "ArdiaSystem/Action/OpenFallbackView.swift": 1,
    "ArdiaSystem/Widgets/MacTabsWidgetContent.swift": 2,
    "ArdiaSystem/Widgets/PinnedSitesWidgetContent.swift": 1,
    "ArdiaSystem/Widgets/RecentTabsWidgetContent.swift": 1,
    "ArdiaWeb/Overlays/PageFailureView.swift": 2,
  ]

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

  static func matchCounts(_ pattern: String, in files: [(relativePath: String, text: String)]) throws -> [String: Int] {
    let expression = try NSRegularExpression(pattern: pattern)
    var counts: [String: Int] = [:]
    for file in files {
      let count = expression.numberOfMatches(in: file.text, range: NSRange(file.text.startIndex..., in: file.text))
      if count > 0 { counts[file.relativePath] = count }
    }
    return counts
  }

  static func ratchetFailures(found: [String: Int], legacy: [String: Int]) -> (added: [String], stale: [String]) {
    let added = found.keys.sorted().compactMap { path -> String? in
      let count = found[path, default: 0]
      let allowed = legacy[path, default: 0]
      return count > allowed ? "\(path) (\(count), allowed \(allowed))" : nil
    }
    let stale = legacy.keys.sorted().compactMap { path -> String? in
      let count = found[path, default: 0]
      let allowed = legacy[path, default: 0]
      return count < allowed ? "\(path) (\(count), baseline \(allowed))" : nil
    }
    return (added, stale)
  }

  @Test func `no raw color literals outside ArdiaDesign`() throws {
    let files = try Self.sourceFiles()
    #expect(!files.isEmpty)
    var offenders: [String] = []
    for file in files {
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

  @Test func `no new raw font sizes outside ArdiaDesign`() throws {
    let found = try Self.matchCounts(Self.rawTypographyPattern, in: Self.sourceFiles())
    let failures = Self.ratchetFailures(found: found, legacy: Self.legacyRawTypography)
    #expect(failures.added.isEmpty, "Use TextRole or FixedFont instead of .system(size:) literals in: \(failures.added.joined(separator: ", "))")
    #expect(failures.stale.isEmpty, "Lower legacyRawTypography for: \(failures.stale.joined(separator: ", "))")
  }

  @Test func `no new hand built controls outside ArdiaDesign`() throws {
    let found = try Self.matchCounts(Self.handBuiltControlPattern, in: Self.sourceFiles())
    let failures = Self.ratchetFailures(found: found, legacy: Self.legacyHandBuiltControls)
    #expect(failures.added.isEmpty, "Use a Button with an ArdiaDesign style instead of onTapGesture or plain styles in: \(failures.added.joined(separator: ", "))")
    #expect(failures.stale.isEmpty, "Lower legacyHandBuiltControls for: \(failures.stale.joined(separator: ", "))")
  }

  @Test func `typography guard catches raw sizes and ignores tokens`() throws {
    let files: [(relativePath: String, text: String)] = [
      ("Feature/Raw.swift", "Text(\"a\").font(.system(size: 17, weight: .medium))\nText(\"b\").font(Font.system(size:12))\nText(\"c\").font(.system(\n  size: 13))"),
      ("Feature/Tokens.swift", "Text(\"a\").textRole(.body).font(.system(size: BarGlyph.nav)).fixedFont(.barHost)"),
    ]
    let found = try Self.matchCounts(Self.rawTypographyPattern, in: files)
    #expect(found == ["Feature/Raw.swift": 3])
    let failures = Self.ratchetFailures(found: found, legacy: ["Feature/Raw.swift": 1, "Feature/Gone.swift": 1])
    #expect(failures.added == ["Feature/Raw.swift (3, allowed 1)"])
    #expect(failures.stale == ["Feature/Gone.swift (0, baseline 1)"])
  }

  @Test func `control guard catches tap gestures and plain styles`() throws {
    let files: [(relativePath: String, text: String)] = [
      ("Feature/Hand.swift", "Color.clear.onTapGesture { }\nButton(\"a\") {}.buttonStyle(.plain)\nButton(\"b\") {}.buttonStyle(PlainButtonStyle())\nButton(\"c\") {}.buttonStyle( .borderless )"),
      ("Feature/Styled.swift", "Button(\"a\") {}.buttonStyle(.ardiaRow)\nButton(\"b\") {}.buttonStyle(.ardia(.primary)).loading(true)"),
    ]
    let found = try Self.matchCounts(Self.handBuiltControlPattern, in: files)
    #expect(found == ["Feature/Hand.swift": 4])
  }

  @Test func `radius guard catches all five corner tiers including badge`() throws {
    let files: [(relativePath: String, text: String)] = [
      ("Feature/Raw.swift", "RoundedRectangle(cornerRadius: 6)\n.clipShape(.rect(cornerRadius: 12))\n.clipShape(.rect(cornerRadius: 38))"),
      ("Feature/Tokens.swift", ".clipShape(.rect(cornerRadius: Radius.badge))\n.clipShape(.rect(cornerRadius: Radius.control))"),
    ]
    let found = try Self.matchCounts(Self.hardcodedRadiusPattern, in: files)
    #expect(found == ["Feature/Raw.swift": 3])
  }
}
