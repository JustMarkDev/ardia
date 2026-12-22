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
  static let columns = 4

  let body: SiteBody
  let press: (String) -> Void
  let pressExtension: (String, NSView) -> Void
  let secondary: (String) -> Void
  var style = PopoverStyle.fallback(site: true)

  func makeController(glass: Bool) -> NSViewController {
    let top = actionRow()
    let extensionsHeader = sectionHeader()
    let grid = extensionGrid()
    var views: [NSView] = [top, extensionsHeader, grid]
    var settingsView: NSView?
    var settingsHeader: NSView?
    if let rows = body.rows {
      let header = PopoverContent.heading("Settings")
      let list = verticalStack(rows.map(settingRow), spacing: 2)
      list.arrangedSubviews.forEach { fillWidth($0, of: list) }
      let bled = bleeding(list, by: style.rowPadding)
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
    stack.setCustomSpacing(style.tileGap, after: extensionsHeader)
    stack.setCustomSpacing(12, after: grid)
    if let settingsHeader, let settingsView {
      stack.setCustomSpacing(4, after: settingsHeader)
      stack.setCustomSpacing(10, after: settingsView)
    }
    return PopoverContent.controller(body: stack, glass: glass, style: style)
  }

  private func actionRow() -> NSView {
    let tiles = body.actions.map { action in
      pinned(
        makeActionTile(
          symbolName: action.symbol, tip: action.title, on: action.on, style: style
        ) {
          press(action.id)
        }, height: style.actionHeight)
    }
    let row = horizontalStack(tiles, spacing: style.tileGap)
    row.distribution = .fillEqually
    return row
  }

  private func sectionHeader() -> NSView {
    let title = PopoverContent.heading("Extensions")
    let manage = linkButton("Manage") { press(body.manage) }
    manage.alphaValue = 0
    let header = RevealHeader(views: [title, spacerView(), manage])
    header.orientation = .horizontal
    header.alignment = .centerY
    header.spacing = style.tileGap
    header.translatesAutoresizingMaskIntoConstraints = false
    header.revealed = manage
    return header
  }

  private func extensionGrid() -> NSView {
    let available = style.width - style.inset * 2
    let column = (available - style.tileGap * CGFloat(Self.columns - 1)) / CGFloat(Self.columns)
    let tiles = body.extensions.map { item -> NSView in
      let icon = decodedImage(item.icon)
      icon?.size = NSSize(width: 18, height: 18)
      let tile = FlatButton(
        symbolName: item.symbol, image: icon, tip: item.name, style: style)
      tile.onPress = { [weak tile] in
        guard let tile else { return }
        pressExtension(item.id, tile)
      }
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
        $0.heightAnchor.constraint(equalToConstant: style.compactHeight).isActive = true
      }
      let line = horizontalStack(cells, spacing: style.tileGap)
      line.alignment = .top
      return line
    }
    return verticalStack(rows, spacing: style.tileGap)
  }

  private func disc(_ name: String, on: Bool) -> NSView {
    let size = style.settingBadge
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
    let content = horizontalStack([disc(row.symbol, on: row.on), text], spacing: style.iconGap)
    let hover = HoverRow(
      content: content,
      insets: NSEdgeInsets(top: 0, left: style.rowPadding, bottom: 0, right: style.rowPadding), style: style,
      highlights: row.clickable)
    hover.heightAnchor.constraint(greaterThanOrEqualToConstant: style.settingHeight).isActive = true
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
      style: style, pad: 30)
    secure.font = .systemFont(ofSize: 13, weight: .semibold)
    switch chip.tone {
    case "caution": secure.contentTintColor = .systemOrange
    case "danger": secure.contentTintColor = .systemRed
    default: break
    }
    secure.onPress = { press(chip.id) }
    secure.heightAnchor.constraint(equalToConstant: style.compactHeight).isActive = true
    let more = FlatButton(
      symbolName: "ellipsis", tip: "More Site Controls", symbolSize: 12, style: style, role: .more)
    more.onPress = { press(self.body.more) }
    more.widthAnchor.constraint(equalToConstant: style.compactHeight).isActive = true
    more.heightAnchor.constraint(equalToConstant: style.compactHeight).isActive = true
    return horizontalStack([secure, spacerView(), more])
  }
}
