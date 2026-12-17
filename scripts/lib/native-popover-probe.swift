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
  static func main() {
    let app = PopoverTestApp.shared as! PopoverTestApp
    app.setActivationPolicy(.prohibited)
    precondition(!app.anchor.isVisible)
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
        ardiaPopoverShow(payload(y: 530), context) { context, text in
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
