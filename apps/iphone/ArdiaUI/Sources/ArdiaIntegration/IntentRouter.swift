import ArdiaShell
import ArdiaSystem
import Foundation

public struct IntentRouter {
  let signer: AppLinkSigner
  let validate: (String) -> String?
  let receive: (URL) -> Void

  public init(signer: AppLinkSigner, validate: @escaping (String) -> String?, receive: @escaping (URL) -> Void) {
    self.signer = signer
    self.validate = validate
    self.receive = receive
  }

  public init(model: AppModel, signer: AppLinkSigner) {
    let core = model.core
    self.init(
      signer: signer,
      validate: { text in
        guard let validated = try? core.validateExternalUrl(text, source: .intent), validated.kind == .web else { return nil }
        return validated.url
      },
      receive: { url in model.receive(url: url) }
    )
  }

  public func route(_ request: SystemRequest) {
    let checked: SystemRequest
    switch request {
    case .open(let url):
      guard let valid = validate(url) else { return }
      checked = .open(url: valid)
    case .search(let query):
      checked = .search(query: IntentInput.searchQuery(query))
    case .tab(let id):
      guard let clean = IntentInput.tabID(id) else { return }
      checked = .tab(id: clean)
    case .voiceSearch, .incognito, .macTabs:
      checked = request
    }
    guard let url = signer.link(for: checked) else { return }
    receive(url)
  }

  public static func intentTabs(_ snapshot: CoreTabsSnapshot) -> [IntentTab] {
    snapshot.tabs
      .filter { !$0.isPrivate && $0.hasPage }
      .map { IntentTab(id: $0.id, title: $0.title, url: $0.url, lastActiveMs: $0.lastActiveMs) }
  }
}
