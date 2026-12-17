import AppKit

final class PopoverTestApp: NSApplication {
  lazy var anchor = NSWindow(
    contentRect: NSRect(x: 0, y: 0, width: 900, height: 600),
    styleMask: [.titled], backing: .buffered, defer: false)
  override var keyWindow: NSWindow? { anchor }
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
      app.events = []
      ardiaPopoverShow(payload(y: 530), context) { context, text in
        let app = Unmanaged<PopoverTestApp>.fromOpaque(context!).takeUnretainedValue()
        app.events.append(String(cString: text!))
      }
      let afterShow = app.events
      ardiaPopoverUpdate(payload(y: 540))
      ardiaPopoverClose()
      precondition(afterShow == ["closed"] && app.events == afterShow, "\(kind) must close exactly once")
    }
  }
}
