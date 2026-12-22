import AppKit

final class Preview: NSObject, NSApplicationDelegate {
  let window = NSWindow(
    contentRect: NSRect(x: 0, y: 0, width: 800, height: 540),
    styleMask: [.titled, .closable, .miniaturizable, .resizable],
    backing: .buffered, defer: false)
  let left = NSButton()
  let right = NSButton()
  let site = NSPopover()
  let downloads = NSPopover()
  let glass = NSButton(checkboxWithTitle: "Liquid Glass", target: nil, action: nil)
  let status = makeLabel("Sample data", color: .secondaryLabelColor)
  var paused = false
  var cleared = false
  var allowed = false

  func applicationDidFinishLaunching(_ notification: Notification) {
    window.title = "Ardia UI Preview — Site Controls & Downloads"
    window.contentMinSize = NSSize(width: 730, height: 500)
    window.center()
    let canvas = window.contentView!
    canvas.wantsLayer = true
    let gradient = CAGradientLayer()
    gradient.colors = [NSColor.systemTeal, .systemIndigo, .systemOrange].map { $0.cgColor }
    gradient.startPoint = CGPoint(x: 0, y: 0)
    gradient.endPoint = CGPoint(x: 1, y: 1)
    gradient.frame = canvas.bounds
    gradient.autoresizingMask = [.layerWidthSizable, .layerHeightSizable]
    canvas.layer?.addSublayer(gradient)
    left.title = "Site Controls"
    left.target = self
    left.action = #selector(openSite)
    right.title = "Downloads"
    right.target = self
    right.action = #selector(openDownloads)
    for (button, position) in [(left, 0.5), (right, 1.5)] {
      button.translatesAutoresizingMaskIntoConstraints = false
      canvas.addSubview(button)
      NSLayoutConstraint(
        item: button, attribute: .centerX, relatedBy: .equal, toItem: canvas, attribute: .centerX,
        multiplier: position, constant: 0
      ).isActive = true
      button.topAnchor.constraint(equalTo: canvas.topAnchor, constant: 24).isActive = true
    }
    glass.state = .on
    glass.target = self
    glass.action = #selector(refresh)
    let reset = NSButton(title: "Reset", target: self, action: #selector(resetSamples))
    let footer = horizontalStack([glass, status, reset], spacing: 18)
    canvas.addSubview(footer)
    footer.centerXAnchor.constraint(equalTo: canvas.centerXAnchor).isActive = true
    footer.bottomAnchor.constraint(equalTo: canvas.bottomAnchor, constant: -18).isActive = true
    window.makeKeyAndOrderFront(nil)
    refresh()
  }

  func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

  @objc func resetSamples() {
    paused = false
    cleared = false
    allowed = false
    status.stringValue = "Sample data"
    refresh()
  }

  @objc func refresh() {
    openSite()
    openDownloads()
  }

  @objc func openSite() {
    let body = SiteBody(
      actions: [
        ("link", "Copy URL"), ("square.and.arrow.up", "Share"), ("bookmark", "Bookmark"),
        ("printer", "Print"),
      ].map {
        SiteAction(id: $0.1, symbol: $0.0, title: $0.1, on: false)
      },
      extensions: [
        ("shield", "Privacy"), ("key", "Passwords"), ("globe", "Translate"),
        ("puzzlepiece.extension", "Extensions"),
      ].map {
        SiteExtension(id: $0.1, name: $0.1, symbol: $0.0, icon: nil)
      }, manage: "Manage extensions",
      rows: [
        SiteRow(
          id: "Camera", symbol: "video.fill", title: "Camera", value: allowed ? "Allow" : "Ask",
          on: allowed, clickable: true),
        SiteRow(
          id: "Microphone", symbol: "mic.fill", title: "Microphone", value: "Ask", on: false,
          clickable: true),
        SiteRow(
          id: "Location", symbol: "location.fill", title: "Location", value: "Block", on: false,
          clickable: true),
      ], chip: SiteChip(id: "Connection", symbol: "lock.fill", title: "Secure", tone: "normal"),
      more: "More")
    let panel = SitePanel(
      body: body, press: action, pressExtension: { id, _ in self.action(id) }, secondary: action)
    show(site, panel.makeController(glass: glass.state == .on))
  }

  @objc func openDownloads() {
    let names = ["Design assets.zip", "Travel notes.pdf", "Mountains.jpg", "Meeting notes.txt"]
    let items = names.prefix(cleared ? 1 : names.count).enumerated().map { i, name in
      DownloadItem(
        id: String(i), name: name,
        status: i == 0
          ? (paused ? "Paused" : "18 MB of 30 MB") : ["", "2.4 MB", "5.1 MB", "12 KB"][i],
        path: "", identity: nil, progress: i == 0 ? 0.6 : nil, paused: i == 0 && paused, blocked: false,
        done: i != 0, exists: true, downloading: i == 0)
    }
    let panel = DownloadsPanel(
      body: DownloadsBody(items: items, clearable: !cleared, clear: "Clear", all: "All downloads"),
      press: action, secondary: action)
    show(downloads, panel.makeController(glass: glass.state == .on))
  }

  func action(_ id: String) {
    status.stringValue = "Preview · " + id
    switch id {
    case "Camera":
      allowed.toggle()
      openSite()
    case "toggle:0":
      paused.toggle()
      openDownloads()
    case "Clear":
      cleared = true
      openDownloads()
    default: break
    }
  }

  func show(_ popover: NSPopover, _ controller: NSViewController) {
    PopoverHost.prepare(popover)
    PopoverHost.extend(controller, by: popover.contentViewController?.view.safeAreaInsets ?? NSEdgeInsets())
    popover.contentViewController = controller
    popover.contentSize = controller.preferredContentSize
    let button = popover === site ? left : right
    if !popover.isShown && !CommandLine.arguments.contains("--check") {
      popover.show(relativeTo: button.bounds, of: button, preferredEdge: .minY)
      PopoverHost.extend(controller, by: controller.view.safeAreaInsets)
    }
  }
}

let app = NSApplication.shared
let preview = Preview()
if CommandLine.arguments.contains("--check") {
  for state in [NSControl.StateValue.off, .on] {
    preview.glass.state = state
    preview.refresh()
    for panel in [preview.site, preview.downloads] {
      let host = panel.contentViewController!.view as! FilledView
      precondition(host.bounds.width == PopoverStyle.fallback(site: panel === preview.site).width && host.bounds.height > 0)
      let transparent = PopoverContent.usesGlass(state == .on) || !PopoverContent.fillsUnderArrow
      precondition(host.fill.alphaComponent == (transparent ? 0 : 1))
    }
    let height = preview.downloads.contentSize.height
    preview.action("Clear")
    precondition(preview.downloads.contentSize.height < height)
    preview.resetSamples()
  }
  exit(0)
}
app.setActivationPolicy(.regular)
app.delegate = preview
app.run()
