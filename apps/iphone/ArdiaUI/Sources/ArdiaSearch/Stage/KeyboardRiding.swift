import SwiftUI
#if canImport(UIKit)
import UIKit

@MainActor
final class KeyboardRider {
  fileprivate weak var controller: KeyboardRidingController?

  func pin() {
    controller?.pin()
  }

  func release(animation: Animation) {
    controller?.release(animation: animation)
  }
}

struct KeyboardRiding<Content: View>: UIViewControllerRepresentable {
  let rider: KeyboardRider
  let content: Content

  func makeCoordinator() -> UIHostingController<Content> {
    let host = UIHostingController(rootView: content)
    host.safeAreaRegions = .container
    host.view.backgroundColor = .clear
    return host
  }

  func makeUIViewController(context: Context) -> KeyboardRidingController {
    let controller = KeyboardRidingController(child: context.coordinator)
    rider.controller = controller
    return controller
  }

  func updateUIViewController(_ controller: KeyboardRidingController, context: Context) {
    context.coordinator.rootView = content
    rider.controller = controller
  }
}

final class KeyboardRidingController: UIViewController {
  private let child: UIViewController
  private var riding: NSLayoutConstraint?
  private var pinned: NSLayoutConstraint?
  private var height: NSLayoutConstraint?

  init(child: UIViewController) {
    self.child = child
    super.init(nibName: nil, bundle: nil)
  }

  required init?(coder: NSCoder) { nil }

  override func viewDidLoad() {
    super.viewDidLoad()
    view.backgroundColor = .clear
    addChild(child)
    let stage = child.view
    stage?.translatesAutoresizingMaskIntoConstraints = false
    if let stage {
      view.addSubview(stage)
      let riding = stage.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor)
      let height = stage.heightAnchor.constraint(equalTo: view.heightAnchor)
      NSLayoutConstraint.activate([
        stage.leadingAnchor.constraint(equalTo: view.leadingAnchor),
        stage.trailingAnchor.constraint(equalTo: view.trailingAnchor),
        height,
        riding,
      ])
      self.riding = riding
      self.height = height
      pinned = stage.bottomAnchor.constraint(equalTo: view.bottomAnchor)
    }
    child.didMove(toParent: self)
  }

  override func viewSafeAreaInsetsDidChange() {
    super.viewSafeAreaInsetsDidChange()
    height?.constant = -view.safeAreaInsets.bottom
  }

  fileprivate func pin() {
    guard let stage = child.view, let riding, let pinned, riding.isActive else { return }
    pinned.constant = stage.frame.maxY - view.bounds.maxY
    riding.isActive = false
    pinned.isActive = true
  }

  fileprivate func release(animation: Animation) {
    guard let riding, let pinned, pinned.isActive else { return }
    pinned.isActive = false
    riding.isActive = true
    UIView.animate(animation) { self.view.layoutIfNeeded() }
  }
}
#else
@MainActor
final class KeyboardRider {
  func pin() {}
  func release(animation: Animation) {}
}

struct KeyboardRiding<Content: View>: View {
  let rider: KeyboardRider
  let content: Content

  var body: some View { content }
}
#endif
