#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

public struct PageMenuRoot: View {
  let route: SheetRoute
  @Environment(AppModel.self) private var model
  @Environment(\.pageMenuSource) private var injected
  @State private var demo: DemoPageMenuSource?

  public init(route: SheetRoute) {
    self.route = route
    let name = PageMenuDemo.argument("ArdiaPageMenuDemo")
    _demo = State(initialValue: name.map { DemoPageMenuSource(facts: DemoPageMenuSource.facts(named: $0)) })
  }

  public var body: some View {
    switch route {
    case .share(let url):
      ShareActivityView(items: model.pageCommands?.shareItems(for: url) ?? URL(string: url).map { [$0] } ?? [])
        .presentationDetents([.medium, .large])
    default:
      PageMenuSheet(source: injected ?? demo ?? ShellPageMenuSource(model: model), startsOnSite: PageMenuDemo.argument("ArdiaPageMenuPage") == "site")
    }
  }
}
#endif
