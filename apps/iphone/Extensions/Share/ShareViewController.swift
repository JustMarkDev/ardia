import ArdiaSystem
import Network
import SwiftUI
import UIKit

final class ShareViewController: UIViewController {
  private var model: ShareSheetModel?
  private var pathMonitor: NWPathMonitor?
  private var loading: Task<Void, Never>?

  override func viewDidLoad() {
    super.viewDidLoad()
    let model = ShareSheetModel(
      outbox: CoreOutboxWriter(),
      recentsStore: DefaultsShareRecentsStore(),
      open: { [weak self] url in
        guard let self else { return false }
        return await ContainingAppOpener.open(url, context: extensionContext, from: self)
      },
      finish: { [weak self] in self?.extensionContext?.completeRequest(returningItems: nil) },
      cancel: { [weak self] in
        self?.extensionContext?.cancelRequest(withError: NSError(domain: NSCocoaErrorDomain, code: NSUserCancelledError))
      }
    )
    self.model = model
    let items = extensionContext?.inputItems.compactMap { $0 as? NSExtensionItem } ?? []
    let request = ShareInputLoader.Request(items: items)
    let icon = SharePreviewIconBox()
    SharePreviewIcon.load(from: items, into: icon)
    let host = UIHostingController(rootView: ShareSheetHost(model: model, icon: icon))
    addChild(host)
    host.view.frame = view.bounds
    host.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
    view.addSubview(host.view)
    host.didMove(toParent: self)
    watchNetwork(model)
    loading = Task {
      async let snapshot = Self.loadSnapshot()
      let item = await ShareInputLoader.read(request, source: .shareExtension, gate: CoreLinkGate())
      model.show(item, snapshot: await snapshot)
    }
  }

  override func viewDidDisappear(_ animated: Bool) {
    super.viewDidDisappear(animated)
    pathMonitor?.cancel()
    loading?.cancel()
  }

  @concurrent
  private static func loadSnapshot() async -> SystemSnapshot {
    SnapshotStore.shared?.load() ?? .empty
  }

  private func watchNetwork(_ model: ShareSheetModel) {
    let monitor = NWPathMonitor()
    monitor.pathUpdateHandler = { path in
      let offline = path.status != .satisfied
      Task { @MainActor in model.setOffline(offline) }
    }
    monitor.start(queue: .global(qos: .utility))
    pathMonitor = monitor
  }
}

struct ShareSheetHost: View {
  let model: ShareSheetModel
  let icon: SharePreviewIconBox

  var body: some View {
    ShareSheetView(model: model, icon: icon.image.map { Image(uiImage: $0) })
  }
}
