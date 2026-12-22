import AppKit

public typealias ArdiaPopoverEvent = @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<CChar>?) -> Void

public typealias ArdiaVerifyDownload = @convention(c) (UnsafePointer<CChar>, UnsafePointer<CChar>?) -> Bool

private struct Header: Decodable {
  let kind: String
  let dark: Bool
  let glass: Bool
  let anchor: [Double]
  let edge: String
}

private struct Envelope<Body: Decodable>: Decodable {
  let style: PopoverStyle?
  let body: Body
}

private func onMain(_ work: @escaping () -> Void) {
  if Thread.isMainThread {
    work()
  } else {
    DispatchQueue.main.sync(execute: work)
  }
}

final class PopoverHost: NSObject {
  static let shared = PopoverHost()

  private(set) var popover: NSPopover?
  private var context: UnsafeMutableRawPointer?
  private var event: ArdiaPopoverEvent?
  private var kind = ""
  private var glass = false
  private weak var anchorWindow: NSWindow?
  private var anchor: [Double] = []
  private var downloads: DownloadsPanel?
  private var verifyDownload: ArdiaVerifyDownload?
  private var monitors: [Any] = []
  private var observers: [NSObjectProtocol] = []

  func show(
    json: String, context: UnsafeMutableRawPointer?, verify: ArdiaVerifyDownload?, event: ArdiaPopoverEvent?
  ) {
    finish()
    verifyDownload = verify
    guard let data = json.data(using: .utf8),
      let header = try? JSONDecoder().decode(Header.self, from: data),
      let anchorWindow = NSApp.keyWindow ?? NSApp.mainWindow,
      anchorWindow.isVisible,
      anchorWindow.sheetParent == nil, anchorWindow.attachedSheet == nil,
      let view = anchorWindow.contentView,
      view.window != nil,
      !view.bounds.isEmpty,
      Self.isValidAnchor(header.anchor)
    else {
      Self.send("closed", context: context, event: event)
      return
    }
    let rect = Self.rect(header.anchor, in: view)
    guard Self.isFiniteRect(rect), let controller = makeController(header, data: data) else {
      Self.send("closed", context: context, event: event)
      return
    }
    self.context = context
    self.event = event
    kind = header.kind
    glass = PopoverContent.usesGlass(header.glass)
    let popover = NSPopover()
    Self.prepare(popover)
    popover.appearance = NSAppearance(named: header.dark ? .darkAqua : .aqua)
    popover.contentViewController = controller
    popover.delegate = self
    self.popover = popover
    popover.show(
      relativeTo: rect, of: view,
      preferredEdge: Self.edge(header.edge, in: view))
    guard popover.isShown, let window = controller.view.window else {
      finish()
      return
    }
    Self.extend(controller, by: controller.view.safeAreaInsets)
    self.anchorWindow = anchorWindow
    anchor = header.anchor
    window.makeKey()
    watchForDismissal()
  }

  func update(json: String) {
    guard let popover, let data = json.data(using: .utf8),
      let header = try? JSONDecoder().decode(Header.self, from: data), header.kind == kind
    else { return }
    guard popover.isShown, popover.contentViewController?.view.window != nil else {
      finish()
      return
    }
    popover.appearance = NSAppearance(named: header.dark ? .darkAqua : .aqua)
    if Self.isValidAnchor(header.anchor) {
      anchor = header.anchor
      reposition()
      guard self.popover === popover else { return }
    }
    if kind == "downloads", glass == PopoverContent.usesGlass(header.glass),
      let next = try? JSONDecoder().decode(Envelope<DownloadsBody>.self, from: data),
      downloads?.style == (next.style ?? .fallback(site: false)),
      downloads?.refresh(with: next.body) == true
    {
      return
    }
    if let controller = makeController(header, data: data) {
      glass = PopoverContent.usesGlass(header.glass)
      Self.extend(controller, by: popover.contentViewController?.view.safeAreaInsets ?? NSEdgeInsets())
      popover.contentViewController = controller
      popover.contentSize = controller.preferredContentSize
    }
  }

  func finish() {
    let context = self.context
    let event = self.event
    let popover = self.popover
    let restoreFocus = NSApp.isActive && popover?.contentViewController?.view.window?.isKeyWindow == true
    self.context = nil
    self.event = nil
    self.popover = nil
    downloads = nil
    monitors.forEach { NSEvent.removeMonitor($0) }
    monitors = []
    observers.forEach { NotificationCenter.default.removeObserver($0) }
    observers = []
    popover?.delegate = nil
    popover?.close()
    if restoreFocus { anchorWindow?.makeKey() }
    anchorWindow = nil
    if context != nil { Self.send("closed", context: context, event: event) }
  }

  private func makeController(_ header: Header, data: Data) -> NSViewController? {
    let press: (String) -> Void = { [weak self] id in self?.emit("press:\(id)") }
    let secondary: (String) -> Void = { [weak self] id in self?.emit("menu:\(id)") }
    switch header.kind {
    case "site":
      guard let envelope = try? JSONDecoder().decode(Envelope<SiteBody>.self, from: data) else {
        return nil
      }
      downloads = nil
      return SitePanel(
        body: envelope.body, press: press,
        pressExtension: { [weak self] id, tile in self?.pressExtension(id, tile: tile) },
        secondary: secondary, style: envelope.style ?? .fallback(site: true)
      ).makeController(glass: header.glass)
    case "downloads":
      guard let envelope = try? JSONDecoder().decode(Envelope<DownloadsBody>.self, from: data) else {
        return nil
      }
      let panel = DownloadsPanel(
        body: envelope.body, press: press, secondary: secondary, style: envelope.style ?? .fallback(site: false))
      if let verifyDownload {
        panel.verify = { item, reply in
          guard !item.path.utf8.contains(0) else { return reply(false) }
          DispatchQueue.global(qos: .userInitiated).async {
            let verified = verifyDownload(item.path, item.identity)
            DispatchQueue.main.async { reply(verified) }
          }
        }
      }
      downloads = panel
      return panel.makeController(glass: header.glass)
    default:
      return nil
    }
  }

  func downloadDragStarted() {
    emit("download-drag")
  }

  private func emit(_ text: String) {
    Self.send(text, context: context, event: event)
  }

  private func pressExtension(_ id: String, tile: NSView) {
    guard let anchorWindow, let view = anchorWindow.contentView, let tileWindow = tile.window else {
      emit("press:\(id)")
      return
    }
    let screen = tileWindow.convertToScreen(tile.convert(tile.bounds, to: nil))
    let rect = view.convert(anchorWindow.convertFromScreen(screen), from: nil)
    guard Self.isFiniteRect(rect) else {
      emit("press:\(id)")
      return
    }
    let y = view.isFlipped ? rect.minY : view.bounds.height - rect.maxY
    emit("press-at:[\(rect.minX),\(y),\(rect.width),\(rect.height)]:\(id)")
  }

  private func watchForDismissal() {
    let outside = NSEvent.addLocalMonitorForEvents(
      matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown, .keyDown]
    ) { [weak self] event in
      guard let self, let popover = self.popover else { return event }
      if event.type == .keyDown {
        guard event.keyCode == 53 else { return event }
        self.finish()
        return nil
      }
      if event.window === popover.contentViewController?.view.window { return event }
      self.finish()
      return event
    }
    let elsewhere = NSEvent.addGlobalMonitorForEvents(
      matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]
    ) { [weak self] _ in self?.finish() }
    monitors = [outside, elsewhere].compactMap { $0 }
    observers = [
      NotificationCenter.default.addObserver(
        forName: NSWindow.didMoveNotification, object: anchorWindow, queue: .main
      ) { [weak self] _ in self?.reposition() },
      NotificationCenter.default.addObserver(
        forName: NSApplication.didResignActiveNotification, object: nil, queue: .main
      ) { [weak self] _ in self?.finish() }
    ]
  }

  static func prepare(_ popover: NSPopover) {
    popover.behavior = .applicationDefined
    popover.animates = false
    if #available(macOS 14.0, *) { popover.hasFullSizeContent = PopoverContent.fillsUnderArrow }
  }

  static func extend(_ controller: NSViewController, by insets: NSEdgeInsets) {
    let body = controller.preferredContentSize
    controller.preferredContentSize = NSSize(
      width: body.width + insets.left + insets.right, height: body.height + insets.top + insets.bottom)
  }

  static func isValidAnchor(_ anchor: [Double]) -> Bool {
    anchor.count == 4 && anchor.allSatisfy(\.isFinite)
  }

  static func isFiniteRect(_ rect: NSRect) -> Bool {
    rect.origin.x.isFinite && rect.origin.y.isFinite && rect.size.width.isFinite
      && rect.size.height.isFinite && rect.size.width > 0 && rect.size.height > 0
  }

  static func canReposition(
    isShown: Bool, hasPopoverWindow: Bool, anchorWindowVisible: Bool, hasViewWindow: Bool,
    viewBounds: NSRect, anchor: [Double]
  ) -> Bool {
    isShown && hasPopoverWindow && anchorWindowVisible && hasViewWindow && !viewBounds.isEmpty
      && isFiniteRect(viewBounds) && isValidAnchor(anchor)
  }

  private func reposition() {
    guard let popover else { return }
    guard let anchorWindow, let view = anchorWindow.contentView,
      Self.canReposition(
        isShown: popover.isShown,
        hasPopoverWindow: popover.contentViewController?.view.window != nil,
        anchorWindowVisible: anchorWindow.isVisible,
        hasViewWindow: view.window != nil,
        viewBounds: view.bounds,
        anchor: anchor)
    else {
      finish()
      return
    }
    let rect = Self.rect(anchor, in: view)
    guard Self.isFiniteRect(rect) else { return }
    if popover.positioningRect != rect { popover.positioningRect = rect }
  }

  static func adjustedAnchor(_ rect: NSRect, visibleFrame: NSRect) -> NSRect {
    guard visibleFrame.size.width > 0, visibleFrame.minX.isFinite, visibleFrame.maxX.isFinite,
      visibleFrame.size.width.isFinite, rect.midX.isFinite
    else { return rect }
    let screenMargin: CGFloat = 14
    let cornerRadius: CGFloat = 20
    let pointerHalfWidth: CGFloat = 14
    let clearance = min(screenMargin + cornerRadius + pointerHalfWidth, visibleFrame.width / 2)
    let center = min(max(rect.midX, visibleFrame.minX + clearance), visibleFrame.maxX - clearance)
    return rect.offsetBy(dx: center - rect.midX, dy: 0)
  }

  static func rect(_ anchor: [Double], in view: NSView) -> NSRect {
    let x = CGFloat(anchor[0])
    let y = CGFloat(anchor[1])
    let width = max(CGFloat(anchor[2]), 1)
    let height = max(CGFloat(anchor[3]), 1)
    let rect = NSRect(
      x: x, y: view.isFlipped ? y : view.bounds.height - y - height, width: width, height: height)
    guard let window = view.window else { return rect }
    let screenRect = window.convertToScreen(view.convert(rect, to: nil))
    let center = NSPoint(x: screenRect.midX, y: screenRect.midY)
    guard let screen = NSScreen.screens.first(where: { $0.frame.contains(center) }) ?? window.screen
    else { return rect }
    let adjusted = adjustedAnchor(screenRect, visibleFrame: screen.visibleFrame)
    return rect.offsetBy(dx: adjusted.midX - screenRect.midX, dy: 0)
  }

  private static func edge(_ name: String, in view: NSView) -> NSRectEdge {
    switch name {
    case "above": return view.isFlipped ? .minY : .maxY
    default: return view.isFlipped ? .maxY : .minY
    }
  }

  static func send(_ text: String, context: UnsafeMutableRawPointer?, event: ArdiaPopoverEvent?) {
    guard let event else { return }
    text.withCString { event(context, $0) }
  }
}

extension PopoverHost: NSPopoverDelegate {
  func popoverDidClose(_ notification: Notification) {
    finish()
  }
}

@_cdecl("ardia_popover_show_with_file_check")
public func ardiaPopoverShow(
  _ json: UnsafePointer<CChar>?, _ context: UnsafeMutableRawPointer?,
  _ verify: ArdiaVerifyDownload?, _ event: ArdiaPopoverEvent?
) {
  let text = json.map { String(cString: $0) } ?? ""
  onMain { PopoverHost.shared.show(json: text, context: context, verify: verify, event: event) }
}

@_cdecl("ardia_popover_update")
public func ardiaPopoverUpdate(_ json: UnsafePointer<CChar>?) {
  let text = json.map { String(cString: $0) } ?? ""
  onMain { PopoverHost.shared.update(json: text) }
}

@_cdecl("ardia_popover_downloads_size")
public func ardiaPopoverDownloadsSize(
  _ json: UnsafePointer<CChar>?, _ width: UnsafeMutablePointer<Double>?,
  _ height: UnsafeMutablePointer<Double>?
) {
  let text = json.map { String(cString: $0) } ?? ""
  guard let data = text.data(using: .utf8),
    let envelope = try? JSONDecoder().decode(Envelope<DownloadsBody>.self, from: data)
  else { return }
  let size = DownloadsPanel(
    body: envelope.body, press: { _ in }, secondary: { _ in }, style: envelope.style ?? .fallback(site: false))
    .makeController(glass: false).preferredContentSize
  width?.pointee = Double(size.width)
  height?.pointee = Double(size.height)
}

@_cdecl("ardia_popover_downloads_open_work")
public func ardiaPopoverDownloadsOpenWork(
  _ iconsReadOnMain: UnsafeMutablePointer<Int>?, _ rowsBuilt: UnsafeMutablePointer<Int>?
) {
  iconsReadOnMain?.pointee = FileIcons.shared.readOnMain
  rowsBuilt?.pointee = DownloadsPanel.rowsBuiltBeforeShowing
}

@_cdecl("ardia_popover_close")
public func ardiaPopoverClose() {
  onMain { PopoverHost.shared.finish() }
}
