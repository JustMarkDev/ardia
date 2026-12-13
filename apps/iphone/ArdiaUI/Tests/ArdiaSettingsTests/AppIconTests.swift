import Foundation
import Testing
@testable import ArdiaSettings

@Suite struct AppIconTests {
  nonisolated static let icons = AppIcon.Style.allCases.flatMap(AppIcon.choices(in:))

  @Test(arguments: icons)
  func alternateNameRoundTrips(icon: AppIcon) {
    #expect(AppIcon(alternateName: icon.alternateName) == icon)
  }

  @Test func onlyThePaintedDefaultIsThePrimaryIcon() {
    #expect(Self.icons.filter { $0.alternateName == nil } == [.standard])
    #expect(AppIcon(.standard, style: .minimal).alternateName == "AppIcon-default-flat")
    #expect(AppIcon(alternateName: "AppIcon-plum-flat") == AppIcon(.plum, style: .minimal))
  }

  @Test(arguments: [nil, "", "AppIcon-", "AppIcon-sunset", "plum", "AppIcon-plum-flat-flat"])
  func unknownNamesFallBackToTheStandardIcon(name: String?) {
    #expect(AppIcon(alternateName: name) == .standard)
  }

  @Test func everyChoiceHasItsIconAndPreviewInTheAppCatalog() throws {
    let catalog = URL(filePath: #filePath)
      .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
      .appending(path: "App/Assets.xcassets")
    try #require(FileManager.default.fileExists(atPath: catalog.path))
    for icon in Self.icons {
      if let name = icon.alternateName {
        #expect(FileManager.default.fileExists(atPath: catalog.appending(path: "\(name).appiconset/Contents.json").path), "\(name)")
      }
      #expect(FileManager.default.fileExists(atPath: catalog.appending(path: "\(icon.previewName).imageset/Contents.json").path), "\(icon.previewName)")
    }
  }

  @Test func summaryNamesTheStyleOnlyWhenMinimal() {
    #expect(AppIcon(.plum).summary == "Plum")
    #expect(AppIcon(.plum, style: .minimal).summary == "Plum, Minimal")
  }
}
