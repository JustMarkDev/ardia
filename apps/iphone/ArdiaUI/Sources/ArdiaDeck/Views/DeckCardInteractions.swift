#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI
import UIKit

enum DeckCardDragKind {
  case link
  case tile
}

enum DeckCardMenuPhase {
  case shown
  case lifted
  case ending
  case ended
}

struct DeckCardInteractions<Face: View>: UIViewRepresentable {
  let tab: DeckTab
  let snapshot: DeckSnapshot
  let outline: DeckCardOutline
  let drag: DeckCardDragKind
  let actions: DeckCardActions
  let face: () -> Face

  func makeUIView(context: Context) -> DeckCardInteractionView {
    DeckCardInteractionView()
  }

  func updateUIView(_ view: DeckCardInteractionView, context: Context) {
    let environment = context.environment
    let face = face
    view.card = DeckCardInteractionView.Card(
      tab: tab,
      snapshot: snapshot,
      outline: outline,
      drag: drag,
      actions: actions,
      render: {
        let renderer = ImageRenderer(content: face().environment(\.self, environment).environment(\.deckFaceIsStill, true))
        renderer.scale = environment.displayScale
        return renderer.uiImage
      }
    )
  }

  static func dismantleUIView(_ view: DeckCardInteractionView, coordinator: ()) {
    view.dismantle()
  }
}

final class DeckCardInteractionView: UIView, UIContextMenuInteractionDelegate, UIDragInteractionDelegate {
  struct Card {
    let tab: DeckTab
    let snapshot: DeckSnapshot
    let outline: DeckCardOutline
    let drag: DeckCardDragKind
    let actions: DeckCardActions
    let render: () -> UIImage?

    var draggable: Bool {
      switch drag {
      case .link: tab.webURL != nil && !tab.isPrivate
      case .tile: true
      }
    }
  }

  var card: Card? {
    didSet {
      dragging.isEnabled = card?.draggable ?? false
      if let landingFace, oldValue?.outline != card?.outline { fade(landingFace) }
    }
  }

  private var menuTab: DeckTab?
  private var image: UIImage?
  private var liftedFace: DeckCardPreviewFace?
  private var landingFace: DeckCardPreviewFace?
  private lazy var menu = UIContextMenuInteraction(delegate: self)
  private lazy var dragging = UIDragInteraction(delegate: self)

  init() {
    super.init(frame: .zero)
    backgroundColor = .clear
    addInteraction(menu)
    addInteraction(dragging)
  }

  @available(*, unavailable)
  required init?(coder: NSCoder) {
    fatalError("init(coder:) has not been implemented")
  }

  override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
    card?.outline.visible(in: bounds).contains(point) ?? false
  }

  func dismantle() {
    guard let tab = menuTab, let actions = card?.actions else { return }
    menuTab = nil
    actions.menuEnded(tab)
  }

  func contextMenuInteraction(_ interaction: UIContextMenuInteraction, configurationForMenuAtLocation location: CGPoint) -> UIContextMenuConfiguration? {
    guard let card, !card.actions.isMenuUp else { return nil }
    image = card.render()
    let tab = card.tab
    let snapshot = card.snapshot
    let actions = card.actions
    return UIContextMenuConfiguration(identifier: tab.id as NSString, previewProvider: nil) { [weak self] _ in
      DeckCardMenu.menu(for: tab, snapshot: snapshot, actions: actions) { url in self?.share(url) }
    }
  }

  func contextMenuInteraction(
    _ interaction: UIContextMenuInteraction,
    configuration: UIContextMenuConfiguration,
    highlightPreviewForItemWithIdentifier identifier: any NSCopying
  ) -> UITargetedPreview? {
    guard let preview = wholePreview(showing: .slice) else { return nil }
    liftedFace = preview.face
    return preview.targeted
  }

  func contextMenuInteraction(
    _ interaction: UIContextMenuInteraction,
    configuration: UIContextMenuConfiguration,
    dismissalPreviewForItemWithIdentifier identifier: any NSCopying
  ) -> UITargetedPreview? {
    guard card?.tab.id == menuTab?.id, let preview = wholePreview(showing: .whole) else { return nil }
    landingFace = preview.face
    return preview.targeted
  }

  func contextMenuInteraction(
    _ interaction: UIContextMenuInteraction,
    willDisplayMenuFor configuration: UIContextMenuConfiguration,
    animator: (any UIContextMenuInteractionAnimating)?
  ) {
    guard let card else { return }
    let tab = card.tab
    let actions = card.actions
    menuTab = tab
    actions.menuShows(tab)
    let lift = { [weak self] in
      guard let self, let card = self.card else { return }
      self.liftedFace?.show(.whole, outline: card.outline)
    }
    guard let animator else {
      lift()
      actions.menuLifted(tab)
      return
    }
    animator.addAnimations(lift)
    animator.addCompletion { actions.menuLifted(tab) }
  }

  func contextMenuInteraction(
    _ interaction: UIContextMenuInteraction,
    willEndFor configuration: UIContextMenuConfiguration,
    animator: (any UIContextMenuInteractionAnimating)?
  ) {
    guard let tab = menuTab, let actions = card?.actions else { return }
    actions.menuEnds(tab)
    guard let animator else {
      finishMenu(tab, actions: actions)
      return
    }
    animator.addAnimations { [weak self] in
      guard let self, let card = self.card else { return }
      self.landingFace?.show(.slice, outline: card.outline)
    }
    animator.addCompletion { [weak self] in
      self?.finishMenu(tab, actions: actions)
    }
  }

  private func fade(_ face: DeckCardPreviewFace) {
    let curve = Motion.contentOut
    let fade = UIViewPropertyAnimator(
      duration: curve.duration,
      controlPoint1: CGPoint(x: curve.x1, y: curve.y1),
      controlPoint2: CGPoint(x: curve.x2, y: curve.y2)
    ) { face.alpha = 0 }
    fade.startAnimation()
  }

  private func finishMenu(_ tab: DeckTab, actions: DeckCardActions) {
    image = nil
    liftedFace = nil
    landingFace = nil
    guard menuTab?.id == tab.id else { return }
    menuTab = nil
    actions.menuEnded(tab)
  }

  func dragInteraction(_ interaction: UIDragInteraction, itemsForBeginning session: any UIDragSession) -> [UIDragItem] {
    guard let card, card.draggable, let provider = itemProvider(for: card) else { return [] }
    if image == nil { image = card.render() }
    card.actions.beginDrag(card.tab)
    let item = UIDragItem(itemProvider: provider)
    item.previewProvider = { [weak self] in self?.dragPreview() }
    return [item]
  }

  func dragInteraction(_ interaction: UIDragInteraction, previewForLifting item: UIDragItem, session: any UIDragSession) -> UITargetedDragPreview? {
    wholePreview(showing: .slice)?.targeted
  }

  func dragInteraction(_ interaction: UIDragInteraction, sessionWillBegin session: any UIDragSession) {
    card?.actions.dragStarted()
  }

  func dragInteraction(_ interaction: UIDragInteraction, session: any UIDragSession, didEndWith operation: UIDropOperation) {
    if menuTab == nil { image = nil }
    card?.actions.dragEnded(operation == .move || operation == .copy)
  }

  private func itemProvider(for card: Card) -> NSItemProvider? {
    switch card.drag {
    case .link:
      card.tab.webURL.map { NSItemProvider(object: $0 as NSURL) }
    case .tile:
      DeckGridTile.provider(for: card.tab)
    }
  }

  private func wholePreview(showing part: DeckCardPreviewFace.Part) -> (targeted: UITargetedDragPreview, face: DeckCardPreviewFace)? {
    guard let card, window != nil else { return nil }
    let outline = card.outline
    let rect = outline.card(in: bounds)
    let face = DeckCardPreviewFace(image: image, size: rect.size)
    face.show(part, outline: outline)
    let parameters = UIDragPreviewParameters()
    parameters.backgroundColor = .clear
    parameters.visiblePath = UIBezierPath(roundedRect: face.bounds, cornerRadius: outline.radius(width: rect.width))
    let targeted = UITargetedDragPreview(
      view: face,
      parameters: parameters,
      target: UIDragPreviewTarget(container: self, center: CGPoint(x: rect.midX, y: rect.midY))
    )
    return (targeted, face)
  }

  private func dragPreview() -> UIDragPreview? {
    guard let card else { return nil }
    let outline = card.outline
    let rect = outline.card(in: bounds)
    let face = DeckCardPreviewFace(image: image, size: rect.size)
    face.show(.whole, outline: outline)
    let parameters = UIDragPreviewParameters()
    parameters.backgroundColor = .clear
    parameters.visiblePath = UIBezierPath(roundedRect: face.bounds, cornerRadius: outline.radius(width: rect.width))
    return UIDragPreview(view: face, parameters: parameters)
  }

  private func share(_ url: URL) {
    guard var presenter = window?.rootViewController else { return }
    while let presented = presenter.presentedViewController, !presented.isBeingDismissed { presenter = presented }
    let controller = UIActivityViewController(activityItems: [url], applicationActivities: nil)
    controller.popoverPresentationController?.sourceView = self
    controller.popoverPresentationController?.sourceRect = card.map { $0.outline.card(in: bounds) } ?? bounds
    presenter.present(controller, animated: true)
  }
}

final class DeckCardPreviewFace: UIView {
  enum Part {
    case slice
    case whole
  }

  private let shade = UIView()
  private let opening = UIView()

  init(image: UIImage?, size: CGSize) {
    super.init(frame: CGRect(origin: .zero, size: size))
    let picture = UIImageView(image: image)
    picture.frame = bounds
    picture.contentMode = .scaleToFill
    addSubview(picture)
    shade.frame = bounds
    shade.backgroundColor = .black
    addSubview(shade)
    opening.backgroundColor = .black
    opening.layer.cornerCurve = .continuous
    mask = opening
  }

  @available(*, unavailable)
  required init?(coder: NSCoder) {
    fatalError("init(coder:) has not been implemented")
  }

  func show(_ part: Part, outline: DeckCardOutline) {
    let shown = part == .whole ? bounds : outline.visible(in: bounds)
    opening.frame = shown
    opening.layer.cornerRadius = outline.radius(width: shown.width)
    shade.alpha = part == .whole ? 0 : outline.dim
  }
}
#endif
