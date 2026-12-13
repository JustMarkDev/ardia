import AppKit
import UniformTypeIdentifiers

struct DownloadItem: Decodable {
  let id: String
  let name: String
  let status: String
  let path: String
  let progress: Float?
  let paused: Bool
  let blocked: Bool
  let done: Bool
  let exists: Bool
  let downloading: Bool
}

struct DownloadsBody: Decodable {
  let items: [DownloadItem]
  let clearable: Bool
  let clear: String
  let all: String
}

final class DownloadRow {
  let view: NSView
  private let status: NSTextField
  private let bar: NSProgressIndicator?

  init(view: NSView, status: NSTextField, bar: NSProgressIndicator?) {
    self.view = view
    self.status = status
    self.bar = bar
  }

  func update(_ item: DownloadItem) {
    status.stringValue = item.status
    if let progress = item.progress { bar?.doubleValue = Double(progress) }
  }
}

final class DownloadsPanel {
  static let width: CGFloat = 300
  static let inset: CGFloat = 12
  static let listLimit: CGFloat = 368

  private(set) var body: DownloadsBody
  private var rows: [String: DownloadRow] = [:]
  private var structure: String
  let press: (String) -> Void
  let secondary: (String) -> Void

  init(body: DownloadsBody, press: @escaping (String) -> Void, secondary: @escaping (String) -> Void) {
    self.body = body
    self.press = press
    self.secondary = secondary
    structure = Self.structure(of: body)
  }

  static func structure(of body: DownloadsBody) -> String {
    let items = body.items.map {
      "\($0.id)|\($0.name)|\($0.done)|\($0.blocked)|\($0.downloading)|\($0.paused)|\($0.exists)"
    }
    return "\(body.clearable)#" + items.joined(separator: ",")
  }

  func refresh(with next: DownloadsBody) -> Bool {
    guard Self.structure(of: next) == structure else { return false }
    body = next
    next.items.forEach { rows[$0.id]?.update($0) }
    return true
  }

  func makeController() -> NSViewController {
    structure = Self.structure(of: body)
    rows = [:]
    let header = makeHeader()
    let list = makeList()
    let all = ClosureButton(title: "Show All Downloads")
    all.bezelStyle = .rounded
    all.controlSize = .large
    all.onPress = { [body = self.body, press = self.press] in press(body.all) }
    let views: [NSView] = [header, list, all]
    let stack = verticalStack(views, spacing: 12)
    views.forEach { fillWidth($0, of: stack) }
    stack.setCustomSpacing(6, after: header)
    return PopoverContent.controller(body: stack, width: Self.width, inset: Self.inset)
  }

  private func makeHeader() -> NSView {
    var views: [NSView] = [
      makeLabel("Downloads", size: 11, weight: .semibold, color: .secondaryLabelColor),
      spacerView(),
    ]
    if body.clearable { views.append(linkButton("Clear") { [body = self.body, press = self.press] in press(body.clear) }) }
    let header = horizontalStack(views)
    header.edgeInsets = NSEdgeInsets(top: 0, left: 8, bottom: 0, right: 8)
    return header
  }

  private func makeList() -> NSView {
    if body.items.isEmpty {
      let empty = makeLabel("No downloads yet", size: 13, color: .secondaryLabelColor)
      let host = horizontalStack([empty])
      host.edgeInsets = NSEdgeInsets(top: 8, left: 8, bottom: 8, right: 8)
      return host
    }
    let built = body.items.map(makeRow)
    built.forEach { rows[$0.0.id] = $0.1 }
    let stack = verticalStack(built.map { $0.1.view }, spacing: 2)
    stack.arrangedSubviews.forEach { fillWidth($0, of: stack) }
    stack.layoutSubtreeIfNeeded()
    let height = stack.fittingSize.height
    guard height > Self.listLimit else { return stack }
    let scroll = NSScrollView()
    scroll.translatesAutoresizingMaskIntoConstraints = false
    scroll.drawsBackground = false
    scroll.hasVerticalScroller = true
    scroll.autohidesScrollers = true
    scroll.scrollerStyle = .overlay
    let document = FlippedView()
    document.translatesAutoresizingMaskIntoConstraints = false
    document.addSubview(stack)
    scroll.documentView = document
    NSLayoutConstraint.activate([
      stack.leadingAnchor.constraint(equalTo: document.leadingAnchor),
      stack.trailingAnchor.constraint(equalTo: document.trailingAnchor),
      stack.topAnchor.constraint(equalTo: document.topAnchor),
      stack.bottomAnchor.constraint(equalTo: document.bottomAnchor),
      document.widthAnchor.constraint(equalTo: scroll.contentView.widthAnchor),
      scroll.heightAnchor.constraint(equalToConstant: Self.listLimit),
    ])
    return scroll
  }

  private func fileIcon(_ item: DownloadItem) -> NSImage {
    if item.exists, !item.path.isEmpty, FileManager.default.fileExists(atPath: item.path) {
      return NSWorkspace.shared.icon(forFile: item.path)
    }
    let ext = (item.name as NSString).pathExtension
    let type = UTType(filenameExtension: ext) ?? .data
    return NSWorkspace.shared.icon(for: type)
  }

  private func rowButton(symbol: String, tip: String, id: String) -> ClosureButton {
    let button = ClosureButton(image: symbolImage(symbol, 15), tip: tip)
    button.isBordered = false
    button.contentTintColor = .secondaryLabelColor
    button.onPress = { [press = self.press] in press(id) }
    button.translatesAutoresizingMaskIntoConstraints = false
    button.widthAnchor.constraint(equalToConstant: 22).isActive = true
    return button
  }

  private func textButton(_ title: String, id: String) -> ClosureButton {
    let button = ClosureButton(title: title)
    button.isBordered = false
    button.font = .systemFont(ofSize: 12, weight: .medium)
    button.contentTintColor = .controlAccentColor
    button.onPress = { [press = self.press] in press(id) }
    return button
  }

  private func makeRow(_ item: DownloadItem) -> (DownloadItem, DownloadRow) {
    let icon = NSImageView(image: fileIcon(item))
    icon.translatesAutoresizingMaskIntoConstraints = false
    icon.alphaValue = item.exists ? 1 : 0.45
    NSLayoutConstraint.activate([
      icon.widthAnchor.constraint(equalToConstant: 28),
      icon.heightAnchor.constraint(equalToConstant: 28),
    ])
    let name = makeLabel(
      item.name, size: 13, weight: .medium, color: item.exists ? .labelColor : .secondaryLabelColor)
    if !item.exists {
      name.attributedStringValue = NSAttributedString(
        string: item.name,
        attributes: [
          .font: NSFont.systemFont(ofSize: 13, weight: .medium),
          .foregroundColor: NSColor.secondaryLabelColor,
          .strikethroughStyle: NSUnderlineStyle.single.rawValue,
        ])
    }
    let status = makeLabel(
      item.status, size: 11, color: item.blocked ? .systemRed : .secondaryLabelColor)
    var lines: [NSView] = [name, status]
    var bar: NSProgressIndicator?
    if let progress = item.progress {
      let indicator = NSProgressIndicator()
      indicator.style = .bar
      indicator.isIndeterminate = false
      indicator.minValue = 0
      indicator.maxValue = 1
      indicator.doubleValue = Double(progress)
      indicator.controlSize = .small
      indicator.translatesAutoresizingMaskIntoConstraints = false
      indicator.heightAnchor.constraint(equalToConstant: 4).isActive = true
      lines.insert(indicator, at: 1)
      bar = indicator
    }
    let text = verticalStack(lines, spacing: 2)
    lines.forEach { fillWidth($0, of: text) }
    if bar != nil {
      text.setCustomSpacing(6, after: name)
      text.setCustomSpacing(5, after: lines[1])
    }
    var trailing: [NSView] = []
    var reveal: NSView?
    if item.blocked {
      trailing = [
        textButton("Keep", id: "keep:\(item.id)"), textButton("Discard", id: "discard:\(item.id)"),
      ]
    } else if item.downloading {
      trailing = [
        rowButton(
          symbol: item.paused ? "play.circle.fill" : "pause.circle.fill",
          tip: item.paused ? "Resume" : "Pause", id: "toggle:\(item.id)"),
        rowButton(symbol: "xmark.circle.fill", tip: "Cancel", id: "cancel:\(item.id)"),
      ]
    } else if item.done {
      let button = rowButton(
        symbol: "magnifyingglass.circle.fill", tip: "Show in Finder", id: "reveal:\(item.id)")
      button.alphaValue = 0
      reveal = button
      trailing = [button]
    }
    let controls = horizontalStack(trailing, spacing: 2)
    controls.widthAnchor.constraint(equalToConstant: controls.fittingSize.width).isActive = true
    let content = NSView()
    content.translatesAutoresizingMaskIntoConstraints = false
    [icon, text, controls].forEach {
      $0.translatesAutoresizingMaskIntoConstraints = false
      content.addSubview($0)
    }
    NSLayoutConstraint.activate([
      icon.leadingAnchor.constraint(equalTo: content.leadingAnchor),
      icon.centerYAnchor.constraint(equalTo: content.centerYAnchor),
      controls.trailingAnchor.constraint(equalTo: content.trailingAnchor),
      controls.centerYAnchor.constraint(equalTo: content.centerYAnchor),
      text.leadingAnchor.constraint(equalTo: icon.trailingAnchor, constant: 10),
      text.trailingAnchor.constraint(
        lessThanOrEqualTo: trailing.isEmpty ? content.trailingAnchor : controls.leadingAnchor,
        constant: trailing.isEmpty ? 0 : -8),
      text.topAnchor.constraint(equalTo: content.topAnchor),
      text.bottomAnchor.constraint(equalTo: content.bottomAnchor),
    ])
    let reach = text.trailingAnchor.constraint(
      equalTo: trailing.isEmpty ? content.trailingAnchor : controls.leadingAnchor,
      constant: trailing.isEmpty ? 0 : -8)
    reach.priority = .defaultHigh
    reach.isActive = true
    let row = HoverRow(
      content: content, insets: NSEdgeInsets(top: 6, left: 8, bottom: 6, right: 8), radius: 10,
      highlights: true)
    row.onHover = { hovering in reveal?.animator().alphaValue = hovering ? 1 : 0 }
    if item.done { row.onClick = { [press = self.press] in press("open:\(item.id)") } }
    row.onSecondary = { [secondary = self.secondary] in secondary("row:\(item.id)") }
    row.setAccessibilityElement(true)
    row.setAccessibilityLabel("\(item.name), \(item.status)")
    return (item, DownloadRow(view: row, status: status, bar: bar))
  }
}
