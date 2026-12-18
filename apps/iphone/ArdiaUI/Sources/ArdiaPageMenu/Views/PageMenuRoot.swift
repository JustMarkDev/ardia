#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

public struct PageMenuRoot<SiteSettings: View>: View {
  let route: SheetRoute
  let siteSettings: (any PageMenuSource, PageMenuSite) -> SiteSettings
  @State private var site: PageMenuSite?
  @Environment(AppModel.self) private var model
  @Environment(\.pageMenuSource) private var injected
  @State private var demo: DemoPageMenuSource?

  public init(route: SheetRoute, @ViewBuilder siteSettings: @escaping (any PageMenuSource, PageMenuSite) -> SiteSettings) {
    self.siteSettings = siteSettings
    self.route = route
    let name = PageMenuDemo.argument("ArdiaPageMenuDemo")
    _demo = State(initialValue: name.map { DemoPageMenuSource(facts: DemoPageMenuSource.facts(named: $0)) })
  }

  public var body: some View {
    let source = injected ?? demo ?? ShellPageMenuSource(model: model)
    switch route {
    case .share(let url):
      ShareActivityView(items: model.pageCommands?.shareItems(for: url) ?? URL(string: url).map { [$0] } ?? [])
        .presentationDetents([.medium, .large])
    default:
      PageMenuSheet(source: source) { site = $0 }
        .sheet(item: $site) { selected in
          siteSettings(source, selected)
            .presentationDetents([.large])
        }
    }
  }
}
#endif
