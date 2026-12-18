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
    guard let (tab, info, url, display) = model?.pageMenuContext else { return nil }
    let host = display.hostUnicode.isEmpty ? display.host : display.hostUnicode
    let isWeb = url.hasPrefix("https://") || url.hasPrefix("http://")
    var facts = PageMenuFacts(
      url: url, title: info?.title ?? tab.title, isWebPage: isWeb, isPrivate: tab.isPrivate,
      site: SiteFacts(host: host, zoomPercent: info?.zoomPercent ?? 100, desktopSite: info?.isDesktopSite ?? false))
    facts.tabID = tab.id
    facts.canPopOutVideo = isWeb && model?.pageCommands?.canPopOutVideo == true
    facts.site.offersBlockers = false
    facts.site.offersNightShade = false
    return facts
  }

  func perform(_ action: PageMenuAction) {
    guard let model else { return }
    switch action {
    case .popOutVideo: model.pageCommands?.popOutVideo()
    case .editAddress:
      model.send(.openSearch(SearchSession(anchor: .address, query: model.selectedTab?.url ?? "", incognito: model.selectedTab?.isPrivate ?? false)))
    case .setDesktopSite(let on): model.pageCommands?.setDesktopSite(on)
    case .setZoom(let percent):
      let current = model.pageCommands?.pageInfo?.zoomPercent ?? 100
      model.pageCommands?.zoom(percent == 100 ? .reset : percent > current ? .zoomIn : .zoomOut)
    default:
      break
    }
  }
}
