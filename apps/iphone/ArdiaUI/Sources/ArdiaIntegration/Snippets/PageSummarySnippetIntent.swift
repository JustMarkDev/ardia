import AppIntents
import ArdiaSystem
import Foundation
import SwiftUI

public struct PageSummarySnippetIntent: SnippetIntent {
  public static let title: LocalizedStringResource = "Page Summary"
  public static let isDiscoverable = false
  public static let authenticationPolicy: IntentAuthenticationPolicy = .requiresLocalDeviceAuthentication

  @Parameter(title: "Tab")
  public var tab: TabEntity

  @Parameter(title: "Summary")
  public var summary: String

  public init() {}

  public init(tab: TabEntity, summary: String) {
    self.tab = tab
    self.summary = summary
  }

  @MainActor
  public func perform() async throws -> some IntentResult & ShowsSnippetView {
    let stillOpen = SystemIntegration.current?.openTabEntity(id: tab.id) != nil
    return .result(
      view: PageSummarySnippet(
        title: tab.name, url: tab.url, lines: SummaryLines.parse(summary), openTab: stillOpen ? OpenTabIntent(target: tab) : nil))
  }
}
