import AppKit
import UniformTypeIdentifiers

struct DownloadItem: Decodable {
  let id: String
  let name: String
  let status: String
  let path: String
  let identity: String?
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

final class DownloadDragSource: NSObject, NSDraggingSource {
  static let shared = DownloadDragSource()

  func draggingSession(
    _ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext
  ) -> NSDragOperation {
    .copy
  }
}

final class DownloadRow: HoverRow {
  typealias Verify = (DownloadItem, @escaping (Bool) -> Void) -> Void

  private let status: NSTextField
  private let bar: NSProgressIndicator?
  private let icon: NSImageView
  private let item: DownloadItem
  private let verify: Verify
  private var press: NSEvent?
  private var dragged = false

  init(
    content: NSView, status: NSTextField, bar: NSProgressIndicator?, icon: NSImageView,
    item: DownloadItem, style: PopoverStyle, rowHeight: CGFloat, verify: @escaping Verify
  ) {
    self.status = status
    self.bar = bar
    self.icon = icon
    self.item = item
    self.verify = verify
    let trailing = item.blocked ? style.rowPadding : (rowHeight - style.buttonSide) / 2
    super.init(
      content: content, insets: NSEdgeInsets(top: 0, left: style.rowPadding, bottom: 0, right: trailing),
      style: style, highlights: true)
    heightAnchor.constraint(equalToConstant: rowHeight).isActive = true
  }
  required init?(coder: NSCoder) { fatalError() }

  func update(_ item: DownloadItem) {
    status.stringValue = item.status
    if let progress = item.progress { bar?.doubleValue = Double(progress) }
  }

  override func hitTest(_ point: NSPoint) -> NSView? {
    guard let hit = super.hitTest(point) else { return nil }
    return hit is NSButton ? hit : self
  }

  override func mouseDown(with event: NSEvent) {
    press = event
    dragged = false
  }

  override func mouseDragged(with event: NSEvent) {
    guard let press, !dragged, item.done, item.exists, !item.blocked, !item.downloading else { return }
    let start = press.locationInWindow
    let point = event.locationInWindow
    guard hypot(point.x - start.x, point.y - start.y) > 2 else { return }
    dragged = true
    verify(item) { [weak self] verified in
      guard let self, verified, self.press === press, self.window?.isVisible == true else { return }
      self.press = nil
      let file = NSURL(fileURLWithPath: self.item.path, isDirectory: false)
      let drag = NSDraggingItem(pasteboardWriter: file)
      let center = self.convert(point, from: nil)
      drag.setDraggingFrame(
        NSRect(x: center.x - 16, y: center.y - 16, width: 32, height: 32), contents: self.icon.image)
      self.startSession(self, drag, event)
    }
  }

  var startSession: (NSView, NSDraggingItem, NSEvent) -> Void = { view, drag, event in
    guard NSEvent.pressedMouseButtons & 1 != 0 else { return }
    view.beginDraggingSession(with: [drag], event: event, source: DownloadDragSource.shared)
    PopoverHost.shared.downloadDragStarted()
  }

  override func mouseUp(with event: NSEvent) {
    defer { press = nil }
    if press != nil, !dragged { super.mouseUp(with: event) }
  }
}

final class FileIcons {
  static let shared = FileIcons()

  private let drawn = NSCache<NSString, NSImage>()
  private var kinds: [String: NSImage] = [:]
  private let queue = DispatchQueue(label: "com.ardia.popovers.file-icons", qos: .userInitiated)
  private(set) var readOnMain = 0

  func kind(of name: String) -> NSImage {
    let ext = (name as NSString).pathExtension.lowercased()
    if let known = kinds[ext] { return known }
    let image = NSWorkspace.shared.icon(for: UTType(filenameExtension: ext) ?? .data)
    kinds[ext] = image
    return image
  }

  func show(_ path: String, in view: NSImageView) {
    let key = path as NSString
    if let known = drawn.object(forKey: key) {
      view.image = known
      return
    }
    queue.async { [weak view] in
      let image = self.read(path)
      DispatchQueue.main.async {
        self.drawn.setObject(image, forKey: key)
        view?.image = image
      }
    }
  }

  private func read(_ path: String) -> NSImage {
    if Thread.isMainThread { readOnMain += 1 }
    return NSWorkspace.shared.icon(forFile: path)
  }
}

final class DownloadsPanel: NSObject, NSTableViewDataSource, NSTableViewDelegate {
  static let listLimit: CGFloat = 368
  static let rowSpacing: CGFloat = 2
  private(set) static var rowsBuiltBeforeShowing = 0

  let style: PopoverStyle
  private(set) var body: DownloadsBody
  private var rows: [String: DownloadRow] = [:]
  private var structure: String
  private weak var table: NSTableView?
  private var heights: [Bool: CGFloat] = [:]
  let press: (String) -> Void
  let secondary: (String) -> Void
  var verify: DownloadRow.Verify = { _, reply in reply(false) }

  init(
    body: DownloadsBody, press: @escaping (String) -> Void, secondary: @escaping (String) -> Void,
    style: PopoverStyle = .fallback(site: false)
  ) {
    self.style = style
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
    guard next.items.count == body.items.count, Self.structure(of: next) == structure,
      zip(body.items, next.items).allSatisfy({ $0.path == $1.path && $0.identity == $1.identity })
    else { return false }
    body = next
    if let table {
      table.enumerateAvailableRowViews { row, index in
        (row.view(atColumn: 0) as? DownloadRow)?.update(next.items[index])
      }
    } else {
      next.items.forEach { rows[$0.id]?.update($0) }
    }
    return true
  }

  func makeController(glass: Bool) -> NSViewController {
    structure = Self.structure(of: body)
    rows = [:]
    Self.rowsBuiltBeforeShowing = 0
    let header = makeHeader()
    let list = makeList()
    let all = FlatButton(
      symbolName: nil, tip: "View all downloads", style: style, role: .footer)
    all.onPress = { [body = self.body, press = self.press] in press(body.all) }
    let label = makeLabel("View all downloads", color: .secondaryLabelColor)
    let arrow = NSImageView(image: symbolImage("chevron.right", 11) ?? NSImage())
    arrow.contentTintColor = .secondaryLabelColor
    let content = horizontalStack([label, spacerView(), arrow])
    all.addSubview(content)
    NSLayoutConstraint.activate([
      all.heightAnchor.constraint(equalToConstant: style.footerHeight),
      content.leadingAnchor.constraint(equalTo: all.leadingAnchor, constant: style.rowPadding),
      content.trailingAnchor.constraint(equalTo: all.trailingAnchor, constant: -style.rowPadding),
      content.centerYAnchor.constraint(equalTo: all.centerYAnchor),
    ])
    let views = [header, bleeding(list, by: style.rowPadding), ruleView(), bleeding(all, by: style.rowPadding)]
    let stack = verticalStack(views, spacing: 5)
    views.forEach { fillWidth($0, of: stack) }
    stack.setCustomSpacing(6, after: header)
    return PopoverContent.controller(body: stack, glass: glass, style: style, bottom: style.inset - style.rowPadding)
  }

  private func makeHeader() -> NSView {
    var views: [NSView] = [
      makeLabel("RECENT DOWNLOADS", size: 11, weight: .semibold, color: .secondaryLabelColor),
      spacerView(),
    ]
    if body.clearable { views.append(linkButton("Clear") { [body = self.body, press = self.press] in press(body.clear) }) }
    let header = horizontalStack(views)
    return header
  }

  private func makeList() -> NSView {
    if body.items.isEmpty {
      let empty = makeLabel("No downloads yet", size: 13, color: .secondaryLabelColor)
      let host = horizontalStack([empty])
      host.edgeInsets = NSEdgeInsets(top: 8, left: style.rowPadding, bottom: 8, right: style.rowPadding)
      return host
    }
    var height = -Self.rowSpacing
    for item in body.items {
      height += rowHeight(item) + Self.rowSpacing
      if height > Self.listLimit { break }
    }
    if height <= Self.listLimit {
      let built = body.items.map { item in
        let row = rows[item.id] ?? makeRow(item)
        rows[item.id] = row
        return row
      }
      let stack = verticalStack(built, spacing: Self.rowSpacing)
      stack.arrangedSubviews.forEach { fillWidth($0, of: stack) }
      return stack
    }
    let table = NSTableView()
    table.headerView = nil
    table.backgroundColor = .clear
    table.style = .plain
    table.selectionHighlightStyle = .none
    table.intercellSpacing = NSSize(width: 0, height: Self.rowSpacing)
    let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("download"))
    column.resizingMask = .autoresizingMask
    table.addTableColumn(column)
    table.columnAutoresizingStyle = .lastColumnOnlyAutoresizingStyle
    table.delegate = self
    table.dataSource = self
    self.table = table
    let scroll = NSScrollView()
    scroll.drawsBackground = false
    scroll.hasVerticalScroller = true
    scroll.autohidesScrollers = true
    scroll.scrollerStyle = .overlay
    scroll.documentView = table
    scroll.heightAnchor.constraint(equalToConstant: Self.listLimit).isActive = true
    return scroll
  }

  func numberOfRows(in tableView: NSTableView) -> Int { body.items.count }

  func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat {
    rowHeight(body.items[row])
  }

  private func rowHeight(_ item: DownloadItem) -> CGFloat {
    let progress = item.progress != nil
    if let height = heights[progress] { return height }
    let row = makeRow(item)
    rows[item.id] = row
    let height = ceil(row.fittingSize.height)
    heights[progress] = height
    return height
  }

  func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
    let item = body.items[row]
    guard let measured = rows.removeValue(forKey: item.id) else { return makeRow(item) }
    measured.update(item)
    return measured
  }

  private func fileIcon(_ item: DownloadItem) -> NSImageView {
    let view = NSImageView(image: FileIcons.shared.kind(of: item.name))
    if item.exists, !item.path.isEmpty {
      FileIcons.shared.show(item.path, in: view)
    }
    return view
  }

  private func rowButton(symbol: String, tip: String, id: String) -> FlatButton {
    let button = FlatButton(
      symbolName: symbol, tip: tip, symbolSize: style.glyph, style: style, role: .download)
    button.contentTintColor = .secondaryLabelColor
    button.onPress = { [press = self.press] in press(id) }
    button.widthAnchor.constraint(equalToConstant: style.buttonSide).isActive = true
    button.heightAnchor.constraint(equalToConstant: style.buttonSide).isActive = true
    return button
  }

  private func textButton(_ title: String, id: String) -> ClosureButton {
    linkButton(title) { [press = self.press] in press(id) }
  }

  private func makeRow(_ item: DownloadItem) -> DownloadRow {
    Self.rowsBuiltBeforeShowing += 1
    let icon = fileIcon(item)
    icon.translatesAutoresizingMaskIntoConstraints = false
    icon.alphaValue = item.exists ? 1 : 0.45
    NSLayoutConstraint.activate([
      icon.widthAnchor.constraint(equalToConstant: style.fileIcon),
      icon.heightAnchor.constraint(equalToConstant: style.fileIcon),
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
          symbol: item.paused ? "play.fill" : "pause.fill",
          tip: item.paused ? "Resume" : "Pause", id: "toggle:\(item.id)"),
        rowButton(symbol: "xmark", tip: "Cancel", id: "cancel:\(item.id)"),
      ]
    } else if item.done {
      let button = rowButton(
        symbol: "magnifyingglass", tip: "Show in Finder", id: "reveal:\(item.id)")
      button.alphaValue = 0
      reveal = button
      trailing = [button]
    }
    let controls = horizontalStack(trailing, spacing: item.blocked ? style.tileGap : 0)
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
      text.leadingAnchor.constraint(equalTo: icon.trailingAnchor, constant: style.iconGap),
      text.trailingAnchor.constraint(
        lessThanOrEqualTo: trailing.isEmpty ? content.trailingAnchor : controls.leadingAnchor,
        constant: trailing.isEmpty ? 0 : -style.tileGap),
      text.centerYAnchor.constraint(equalTo: content.centerYAnchor),
    ])
    let reach = text.trailingAnchor.constraint(
      equalTo: trailing.isEmpty ? content.trailingAnchor : controls.leadingAnchor,
      constant: trailing.isEmpty ? 0 : -style.tileGap)
    reach.priority = .defaultHigh
    reach.isActive = true
    let rowHeight = max(style.downloadHeight, 2 * ceil((ceil(text.fittingSize.height) + style.tileGap) / 2))
    let row = DownloadRow(
      content: content, status: status, bar: bar, icon: icon, item: item,
      style: style, rowHeight: rowHeight, verify: verify)
    row.onHover = { hovering in reveal?.animator().alphaValue = hovering ? 1 : 0 }
    if item.done { row.onClick = { [press = self.press] in press("open:\(item.id)") } }
    row.onSecondary = { [secondary = self.secondary] in secondary("row:\(item.id)") }
    row.setAccessibilityElement(true)
    row.setAccessibilityLabel("\(item.name), \(item.status)")
    return row
  }
}
