import ArdiaSystem
import SwiftUI
import UIKit

final class OpenInArdiaViewController: UIViewController {
  private var didStart = false

  override func viewDidLoad() {
    super.viewDidLoad()
    view.backgroundColor = .clear
  }

  override func viewDidAppear(_ animated: Bool) {
    super.viewDidAppear(animated)
    guard !didStart else { return }
    didStart = true
    let request = ShareInputLoader.Request(items: extensionContext?.inputItems.compactMap { $0 as? NSExtensionItem } ?? [])
    Task { await openPage(request) }
  }

  private func openPage(_ request: ShareInputLoader.Request) async {
    let item = await ShareInputLoader.read(request, source: .actionExtension, gate: CoreLinkGate())
    let fallback = await ActionOpenFlow.run(
      item,
      open: { [weak self] url in
        guard let self else { return false }
        return await ContainingAppOpener.open(url, context: extensionContext, from: self)
      },
      outbox: CoreOutboxWriter()
    )
    if let fallback {
      show(OpenFallbackView(fallback: fallback) { [weak self] in self?.finish() })
    } else {
      finish()
    }
  }

  private func show(_ content: OpenFallbackView) {
    let host = UIHostingController(rootView: content)
    host.view.backgroundColor = .clear
    addChild(host)
    host.view.frame = view.bounds
    host.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
    view.addSubview(host.view)
    host.didMove(toParent: self)
  }

  private func finish() {
    extensionContext?.completeRequest(returningItems: nil)
  }
}
