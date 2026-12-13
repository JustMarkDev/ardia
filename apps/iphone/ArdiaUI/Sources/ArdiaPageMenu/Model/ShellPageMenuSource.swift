import ArdiaDesign
import ArdiaShell
import Foundation
import Observation

@Observable
final class ShellPageMenuSource: PageMenuSource {
  @ObservationIgnored private weak var model: AppModel?

  init(model: AppModel) {
    self.model = model
  }

  var facts: PageMenuFacts? {
    guard let tab = model?.selectedTab else { return nil }
    let display = model?.core.displayUrl(tab.url)
    let isWeb = tab.url.hasPrefix("https://") || tab.url.hasPrefix("http://")
    return PageMenuFacts(url: tab.url, title: tab.title, isWebPage: isWeb, isPrivate: tab.isPrivate, site: SiteFacts(host: display?.hostUnicode ?? ""))
  }

  func perform(_ action: PageMenuAction) {
    guard let model else { return }
    switch action {
    case .editAddress:
      model.send(.openSearch(SearchSession(anchor: .address, query: model.selectedTab?.url ?? "", incognito: model.selectedTab?.isPrivate ?? false)))
    case .allSiteSettings:
      model.send(.present(.settings(page: "siteSettings")))
    default:
      break
    }
  }
}
