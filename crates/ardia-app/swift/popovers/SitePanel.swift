import AppKit

struct SiteAction: Decodable {
  let id: String
  let symbol: String
  let title: String
  let on: Bool
}

struct SiteExtension: Decodable {
  let id: String
  let name: String
  let symbol: String
  let icon: String?
}

struct SiteRow: Decodable {
  let id: String
  let symbol: String
  let title: String
  let value: String
  let on: Bool
  let clickable: Bool
}

struct SiteChip: Decodable {
  let id: String
  let symbol: String
  let title: String
  let tone: String
}

struct SiteBody: Decodable {
  let actions: [SiteAction]
  let extensions: [SiteExtension]
  let manage: String
  let rows: [SiteRow]?
  let chip: SiteChip
  let more: String
}

struct SitePanel {
  static let width: CGFloat = 300
  static let inset: CGFloat = 14
  static let columns = 4
  static let gap: CGFloat = 8

  let body: SiteBody
  let glass: Bool
  let press: (String) -> Void
  let secondary: (String) -> Void

  func makeController() -> NSViewController {
    let top = actionRow()
    let extensionsHeader = sectionHeader()
    let grid = extensionGrid()
    var views: [NSView] = [top, extensionsHeader, grid]
    var settingsView: NSView?
    var settingsHeader: NSView?
    if let rows = body.rows {
      let header = makeLabel("Settings", size: 13, weight: .semibold)
      let list = verticalStack(rows.map(settingRow), spacing: 2)
      list.arrangedSubviews.forEach { fillWidth($0, of: list) }
      let bled = bleeding(list, by: 6)
      views += [header, bled]
      settingsHeader = header
      settingsView = bled
    }
    views += [ruleView(), footer()]
    let stack = verticalStack(views, spacing: 12)
    views.forEach { view in
      if view === grid { return }
      fillWidth(view, of: stack)
    }
    stack.setCustomSpacing(8, after: extensionsHeader)
    stack.setCustomSpacing(12, after: grid)
    if let settingsHeader, let settingsView {
      stack.setCustomSpacing(4, after: settingsHeader)
      stack.setCustomSpacing(10, after: settingsView)
    }
    return PopoverContent.controller(body: stack, width: Self.width, inset: Self.inset)
  }

  private func actionRow() -> NSView {
    let tiles = body.actions.map { action in
      pinned(
        makeActionTile(
          symbolName: action.symbol, tip: action.title, on: action.on, glass: glass
        ) {
          press(action.id)
        }, height: 34)
    }
    let row = horizontalStack(tiles, spacing: Self.gap)
    row.distribution = .fillEqually
    return row
  }

  private func sectionHeader() -> NSView {
    let title = makeLabel("Extensions", size: 13, weight: .semibold)
    let manage = linkButton("Manage") { press(body.manage) }
    manage.alphaValue = 0
    let header = RevealHeader(views: [title, spacerView(), manage])
    header.orientation = .horizontal
    header.alignment = .centerY
    header.spacing = 8
    header.translatesAutoresizingMaskIntoConstraints = false
    header.revealed = manage
    return header
  }

  private func extensionGrid() -> NSView {
    let available = Self.width - Self.inset * 2
    let column = (available - Self.gap * CGFloat(Self.columns - 1)) / CGFloat(Self.columns)
    let tiles = body.extensions.map { item -> NSView in
      let icon = decodedImage(item.icon)
      icon?.size = NSSize(width: 18, height: 18)
      let tile = FlatButton(
        symbolName: item.symbol, image: icon, tip: item.name, fill: Tint.tonal,
        hoverFill: Tint.tonalHover, radius: 9)
      tile.onPress = { press(item.id) }
      tile.onSecondary = { secondary(item.id) }
      return tile
    }
    let rows = stride(from: 0, to: tiles.count, by: Self.columns).map { start -> NSView in
      var cells = Array(tiles[start..<min(start + Self.columns, tiles.count)])
      while cells.count < Self.columns {
        let gap = NSView()
        gap.translatesAutoresizingMaskIntoConstraints = false
        cells.append(gap)
      }
      cells.forEach {
        $0.widthAnchor.constraint(equalToConstant: column).isActive = true
        $0.heightAnchor.constraint(equalToConstant: 32).isActive = true
      }
      let line = horizontalStack(cells, spacing: Self.gap)
      line.alignment = .top
      return line
    }
    return verticalStack(rows, spacing: Self.gap)
  }

  private func disc(_ name: String, on: Bool) -> NSView {
    let size: CGFloat = 30
    let fill: NSColor = on ? .controlAccentColor : NSColor.controlAccentColor.withAlphaComponent(0.4)
    let view = FilledView(fill: fill, radius: size / 2)
    let glyph = NSImageView(image: symbolImage(name, 13, .semibold) ?? NSImage())
    glyph.contentTintColor = .white
    glyph.translatesAutoresizingMaskIntoConstraints = false
    view.addSubview(glyph)
    NSLayoutConstraint.activate([
      view.widthAnchor.constraint(equalToConstant: size),
      view.heightAnchor.constraint(equalToConstant: size),
      glyph.centerXAnchor.constraint(equalTo: view.centerXAnchor),
      glyph.centerYAnchor.constraint(equalTo: view.centerYAnchor),
    ])
    return view
  }

  private func settingRow(_ row: SiteRow) -> NSView {
    let text = verticalStack(
      [
        makeLabel(row.title, size: 13, weight: .semibold),
        makeLabel(row.value, size: 12, color: .secondaryLabelColor),
      ], spacing: 0)
    let content = horizontalStack([disc(row.symbol, on: row.on), text], spacing: 10)
    let hover = HoverRow(
      content: content, insets: NSEdgeInsets(top: 4, left: 6, bottom: 4, right: 6), radius: 8,
      highlights: false)
    if row.clickable { hover.onClick = { press(row.id) } }
    hover.setAccessibilityElement(true)
    hover.setAccessibilityLabel("\(row.title): \(row.value)")
    if row.clickable { hover.setAccessibilityRole(.button) }
    return hover
  }

  private func footer() -> NSView {
    let chip = body.chip
    let secure = FlatButton(
      symbolName: chip.symbol, title: " \(chip.title)", tip: "Connection Details", symbolSize: 12,
      fill: Tint.tonal, hoverFill: Tint.tonalHover, radius: 10, pad: 30)
    secure.font = .systemFont(ofSize: 13, weight: .semibold)
    switch chip.tone {
    case "caution": secure.contentTintColor = .systemOrange
    case "danger": secure.contentTintColor = .systemRed
    default: break
    }
    secure.onPress = { press(chip.id) }
    secure.heightAnchor.constraint(equalToConstant: 32).isActive = true
    let more = FlatButton(
      symbolName: "ellipsis", tip: "More Site Controls", symbolSize: 13, fill: Tint.tonal,
      hoverFill: Tint.tonalHover, radius: 16)
    more.onPress = { press(self.body.more) }
    more.widthAnchor.constraint(equalToConstant: 32).isActive = true
    more.heightAnchor.constraint(equalToConstant: 32).isActive = true
    return horizontalStack([secure, spacerView(), more])
  }
}

enum PopoverContent {
  static func controller(body: NSView, width: CGFloat, inset: CGFloat) -> NSViewController {
    let controller = NSViewController()
    let host = NSView()
    body.translatesAutoresizingMaskIntoConstraints = false
    host.addSubview(body)
    NSLayoutConstraint.activate([
      host.widthAnchor.constraint(equalToConstant: width),
      body.leadingAnchor.constraint(equalTo: host.leadingAnchor, constant: inset),
      body.trailingAnchor.constraint(equalTo: host.trailingAnchor, constant: -inset),
      body.topAnchor.constraint(equalTo: host.topAnchor, constant: inset),
      body.bottomAnchor.constraint(equalTo: host.bottomAnchor, constant: -inset),
    ])
    controller.view = host
    host.layoutSubtreeIfNeeded()
    let size = NSSize(width: width, height: ceil(host.fittingSize.height))
    host.setFrameSize(size)
    controller.preferredContentSize = size
    return controller
  }
}
