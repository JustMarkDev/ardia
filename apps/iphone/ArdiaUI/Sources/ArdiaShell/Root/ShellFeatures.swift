import SwiftUI

public struct ShellFeatures {
  public var start: () -> AnyView
  public var browsing: () -> AnyView
  public var deck: () -> AnyView
  public var search: () -> AnyView
  public var sheet: (SheetRoute) -> AnyView
  public var cover: (CoverRoute) -> AnyView
  public var onboarding: () -> AnyView
  public var miniPlayer: () -> AnyView

  public init(
    start: @escaping () -> AnyView = { AnyView(PlaceholderStart()) },
    browsing: @escaping () -> AnyView = { AnyView(PlaceholderSurface(title: "Browsing", systemImage: "safari")) },
    deck: @escaping () -> AnyView = { AnyView(PlaceholderSurface(title: "Tabs", systemImage: "square.on.square")) },
    search: @escaping () -> AnyView = { AnyView(PlaceholderSearch()) },
    sheet: @escaping (SheetRoute) -> AnyView = { AnyView(PlaceholderSheet(route: $0)) },
    cover: @escaping (CoverRoute) -> AnyView = { AnyView(PlaceholderCover(route: $0)) },
    onboarding: @escaping () -> AnyView = { AnyView(PlaceholderOnboarding()) },
    miniPlayer: @escaping () -> AnyView = { AnyView(EmptyView()) }
  ) {
    self.start = start
    self.browsing = browsing
    self.deck = deck
    self.search = search
    self.sheet = sheet
    self.cover = cover
    self.onboarding = onboarding
    self.miniPlayer = miniPlayer
  }

  public static let placeholders = ShellFeatures()
}
