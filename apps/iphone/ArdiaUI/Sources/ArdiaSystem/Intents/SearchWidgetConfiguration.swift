import AppIntents
import Foundation
import WidgetKit

public struct SearchWidgetConfiguration: WidgetConfigurationIntent {
  public static let title: LocalizedStringResource = "Search Widget Settings"
  public static let description = IntentDescription("Customize the appearance.")

  @Parameter(title: "Show Background", default: true)
  public var showBackground: Bool

  public init() {}
}
