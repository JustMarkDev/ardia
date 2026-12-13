#if canImport(UIKit)
import ArdiaDesign
import ArdiaShell
import ArdiaWeb
import SwiftUI

public struct ReaderRoot: View {
  @Environment(AppModel.self) private var model
  let route: CoverRoute
  private let session: WebSession

  public init(route: CoverRoute, session: WebSession = .shared) {
    self.route = route
    self.session = session
  }

  public var body: some View {
    if route == .reader, let tab = session.liveTab {
      ReaderView(phase: tab.state.reader) { model.send(.dismissCover) }
        .onAppear { if tab.state.reader == nil { tab.showReader() } }
        .onDisappear { tab.hideReader() }
    } else if route == .browseForMe {
      BrowseForMeRoot()
    } else {
      PlaceholderCover(route: route)
    }
  }
}
#else
import ArdiaDesign
import ArdiaShell
import SwiftUI

public struct ReaderRoot: View {
  let route: CoverRoute

  public init(route: CoverRoute) {
    self.route = route
  }

  public var body: some View {
    PlaceholderCover(route: route)
  }
}
#endif
