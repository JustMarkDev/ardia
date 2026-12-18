import AppKit

final class AnchorWindow: NSWindow {
  var keyRequests = 0
  override func makeKey() { keyRequests += 1 }
}

final class PopoverTestApp: NSApplication {
  lazy var anchor = AnchorWindow(
    contentRect: NSRect(x: 0, y: 0, width: 900, height: 600),
    styleMask: [.titled], backing: .buffered, defer: false)
  lazy var selected: NSWindow? = anchor
  override var keyWindow: NSWindow? { selected }
  var events: [String] = []
}

@main
struct NativePopoverProbe {
  static func checkDownloadGestures(_ window: NSWindow) {
    let json = #"""
      {"items":[{"id":"1","name":"report.pdf","status":"1 KB","path":"/report.pdf",
        "paused":false,"blocked":false,"done":true,"exists":true,"downloading":false}],
        "clearable":false,"clear":"Clear","all":"Show All"}
      """#
    let body = try! JSONDecoder().decode(DownloadsBody.self, from: Data(json.utf8))
    var actions: [String] = []
    let panel = DownloadsPanel(body: body, press: { actions.append($0) }, secondary: { actions.append($0) })
    var checks: [(Bool) -> Void] = []
    panel.verify = { item, reply in
      precondition(item.path == "/report.pdf")
      checks.append(reply)
    }
    let controller = panel.makeController(glass: false)
    window.contentView = controller.view
    window.level = NSWindow.Level(rawValue: -1000000)
    window.alphaValue = 0
    window.orderBack(nil)
    defer { window.orderOut(nil) }
    controller.view.layoutSubtreeIfNeeded()
    func find<T: NSView>(_ type: T.Type, in view: NSView) -> T? {
      if let match = view as? T { return match }
      return view.subviews.lazy.compactMap { find(type, in: $0) }.first
    }
    let row = find(DownloadRow.self, in: controller.view)!
    var files: [URL] = []
    row.startSession = { _, drag, event in
      precondition(event.type == .leftMouseDragged)
      files.append(drag.item as! URL)
    }
    let label = find(NSTextField.self, in: row)!
    let point = label.convert(NSPoint(x: 4, y: label.bounds.midY), to: nil)
    func send(_ type: NSEvent.EventType, dx: CGFloat = 0) {
      let event = NSEvent.mouseEvent(
        with: type, location: NSPoint(x: point.x + dx, y: point.y), modifierFlags: [],
        timestamp: 1, windowNumber: window.windowNumber, context: nil, eventNumber: 1,
        clickCount: 1, pressure: 1)!
      window.sendEvent(event)
    }
    send(.leftMouseDown)
    send(.leftMouseDragged, dx: 1)
    send(.leftMouseUp, dx: 1)
    send(.rightMouseDown)
    send(.rightMouseUp)
    let reveal = find(ClosureButton.self, in: row)!
    reveal.alphaValue = 1
    let center = reveal.convert(NSPoint(x: reveal.bounds.midX, y: reveal.bounds.midY), to: row.superview)
    precondition(row.hitTest(center) === reveal)
    reveal.performClick(nil)
    precondition(actions == ["open:1", "row:1", "reveal:1"], "row actions: \(actions)")
    precondition(checks.isEmpty)
    actions.removeAll()
    send(.leftMouseDown)
    send(.leftMouseDragged, dx: 20)
    send(.leftMouseUp)
    precondition(actions.isEmpty, "a drag released over its row must not open the file")
    send(.leftMouseDown)
    send(.leftMouseDragged, dx: 20)
    send(.leftMouseDragged, dx: 25)
    precondition(checks.count == 2)
    checks[0](true)
    checks[1](false)
    send(.leftMouseUp)
    precondition(files.isEmpty && actions.isEmpty, "ignore stale checks and deleted files")
    send(.leftMouseDown)
    send(.leftMouseDragged, dx: 20)
    checks[2](true)
    send(.leftMouseUp)
    precondition(files == [URL(fileURLWithPath: "/report.pdf")] && actions.isEmpty)
    for state in [#""exists":false,"downloading":false"#, #""exists":true,"downloading":true"#] {
      let disabled = json.replacingOccurrences(
        of: #""done":true,"exists":true,"downloading":false"#, with: #""done":false,"# + state)
      let body = try! JSONDecoder().decode(DownloadsBody.self, from: Data(disabled.utf8))
      let panel = DownloadsPanel(body: body, press: { _ in preconditionFailure() }, secondary: { _ in })
      panel.verify = { _, _ in preconditionFailure("ineligible row requested a drag") }
      window.contentView = panel.makeController(glass: false).view
      window.contentView!.layoutSubtreeIfNeeded()
      send(.leftMouseDown)
      send(.leftMouseDragged, dx: 20)
      send(.leftMouseUp)
    }
  }

  static func main() {
    let app = PopoverTestApp.shared as! PopoverTestApp
    app.setActivationPolicy(.prohibited)
    precondition(!app.anchor.isVisible)
    checkDownloadGestures(AnchorWindow(
      contentRect: NSRect(x: 0, y: 0, width: 300, height: 150),
      styleMask: [.borderless], backing: .buffered, defer: false))
    for origin in [CGFloat(0), -1440, 1920] {
      let frame = NSRect(x: origin, y: 0, width: 1440, height: 900)
      for (x, expected) in [(22, 48), (48, 48), (540, 540), (1392, 1392), (1418, 1392)] {
        let rect = NSRect(x: origin + CGFloat(x) - 15, y: 100, width: 30, height: 30)
        let adjusted = PopoverHost.adjustedAnchor(rect, visibleFrame: frame)
        precondition(adjusted == rect.offsetBy(dx: CGFloat(expected - x), dy: 0))
      }
    }
    if let screen = NSScreen.main, let view = app.anchor.contentView {
      let frame = screen.visibleFrame
      let width = view.bounds.width
      let height = view.bounds.height
      for (origin, x, expected) in [
        (frame.minX, 22.0, frame.minX + 48),
        (frame.minX + 80, 22.0, frame.minX + 102),
        (frame.maxX - width, width - 22, frame.maxX - 48),
      ] {
        app.anchor.setFrameOrigin(NSPoint(x: origin, y: frame.midY - height / 2))
        let rect = PopoverHost.rect([x - 15, 100, 30, 30], in: view)
        let placed = app.anchor.convertToScreen(view.convert(rect, to: nil))
        precondition(abs(placed.midX - expected) < 0.01, "Unexpected pointer at \(placed.midX), wanted \(expected)")
        precondition(rect.minY == height - 130 && rect.size == NSSize(width: 30, height: 30))
      }
    }
    let context = Unmanaged.passUnretained(app).toOpaque()
    let panels = [
      ("downloads", #"{"items":[],"clearable":false,"clear":"Clear","all":"Show All"}"#),
      ("site", #"{"actions":[],"extensions":[],"manage":"Manage","chip":{"id":"a","symbol":"lock","title":"Site","tone":"normal"},"more":"More"}"#),
    ]
    for (kind, body) in panels {
      func payload(y: Int) -> String {
        """
        {"kind":"\(kind)","body":\(body),"anchor":[10,\(y),30,30],"edge":"above","dark":false,"glass":false}
        """
      }
      func show() {
        app.events = []
        app.selected = app.anchor
        ardiaPopoverShow(payload(y: 530), context, nil) { context, text in
          let app = Unmanaged<PopoverTestApp>.fromOpaque(context!).takeUnretainedValue()
          app.events.append(String(cString: text!))
        }
      }
      show()
      let afterShow = app.events
      ardiaPopoverUpdate(payload(y: 540))
      ardiaPopoverClose()
      precondition(afterShow == ["closed"] && app.events == afterShow, "\(kind) must close exactly once")

      app.anchor.level = NSWindow.Level(rawValue: -1000000)
      app.anchor.alphaValue = 0
      app.anchor.orderBack(nil)
      show()
      precondition(app.events.isEmpty, "\(kind) must open before switching windows")
      app.selected = NSWindow()
      app.anchor.keyRequests = 0
      NotificationCenter.default.post(name: NSApplication.didResignActiveNotification, object: app)
      precondition(app.events == ["closed"], "\(kind) must close on deactivation")
      precondition(app.anchor.keyRequests == 0, "\(kind) must not take focus back from another window")
      app.anchor.orderOut(nil)
    }
  }
}
