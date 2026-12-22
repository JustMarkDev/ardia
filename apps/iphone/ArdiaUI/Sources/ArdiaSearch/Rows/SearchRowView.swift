import ArdiaDesign
import SwiftUI

nonisolated enum RowMetrics {
  static let minHeight: CGFloat = HitTarget.minimum
  static let spacing = Spacing.small
  static let verticalInset = Spacing.hairline
  static let corner: CGFloat = Radius.row
  static let leading = Spacing.medium
  static let symbolSize = leading * SymbolSlot.pointsPerSide
  static let trailingGlyph = TextRole.supporting.referenceSize
  static let trailingSlot: CGFloat = HitTarget.minimum
}

nonisolated enum SymbolSlot {
  static let pointsPerSide: CGFloat = 0.78
}

nonisolated enum SearchInk {
  static let primary = SemanticColor.text.scheme
  static let secondary = SemanticColor.supporting.scheme
  static let tertiary = ColorRoles.tertiaryInk
  static let rowIcon = SemanticColor.icon.scheme
  static let rule = SemanticColor.border.scheme

  static func color(_ role: SchemeColor, scheme: ColorScheme, incognito: Bool) -> Color {
    role.resolved(for: incognito ? .dark : scheme).color
  }
}

nonisolated struct RowPlacement: Equatable, Sendable {
  let leadingInset: CGFloat
  let accessoryInset: CGFloat
  let fieldBelow: Bool

  var textTrailing: CGFloat { leadingInset }

  static let aboveField = RowPlacement(
    leadingInset: SearchGeometry.fieldLeading,
    accessoryInset: SearchGeometry.fieldTrailing,
    fieldBelow: true
  )
  static let belowField = RowPlacement(leadingInset: Spacing.small, accessoryInset: 0, fieldBelow: false)
}

nonisolated enum SearchRowGroup: Hashable, Sendable {
  case shortcut
  case recent
  case mac
  case result

  init(_ kind: SearchRow.Kind) {
    switch kind {
    case .currentPage, .paste: self = .shortcut
    case .query(_, _, _, let remembered): self = remembered ? .recent : .result
    case .macTab: self = .mac
    case .page, .calculator, .browseForMe, .settings: self = .result
    }
  }
}

nonisolated struct SearchRowSection: Identifiable, Equatable, Sendable {
  struct Entry: Equatable, Sendable {
    let index: Int
    let row: SearchRow
  }

  let group: SearchRowGroup
  var entries: [Entry]

  var id: String { "section:" + (entries.first?.row.id ?? "") }

  static func split(_ rows: [SearchRow], nearestFirst: Bool) -> [SearchRowSection] {
    var sections: [SearchRowSection] = []
    for (index, row) in rows.enumerated() {
      let group = SearchRowGroup(row.kind)
      let entry = Entry(index: index, row: row)
      if sections.last?.group == group {
        sections[sections.count - 1].entries.append(entry)
      } else {
        sections.append(SearchRowSection(group: group, entries: [entry]))
      }
    }
    guard !nearestFirst else { return sections }
    return sections.reversed().map { SearchRowSection(group: $0.group, entries: $0.entries.reversed()) }
  }
}

struct SearchRowActions {
  var open: (SearchRow) -> Void
  var fill: (SearchRow) -> Void
  var copyLink: (String) -> Void
  var copyValue: (String) -> Void
  var share: (String) -> Void
  var openOtherSide: (SearchRow) -> Void
  var delete: (String) -> Void
}

struct SearchRowView: View, Equatable {
  let row: SearchRow
  let typedPrefix: Int?
  let incognito: Bool
  let highlighted: Bool
  let wraps: Bool
  let placement: RowPlacement
  let actions: SearchRowActions

  @Environment(\.colorScheme) private var scheme

  nonisolated static func == (lhs: SearchRowView, rhs: SearchRowView) -> Bool {
    lhs.row == rhs.row && lhs.typedPrefix == rhs.typedPrefix && lhs.incognito == rhs.incognito
      && lhs.highlighted == rhs.highlighted && lhs.wraps == rhs.wraps && lhs.placement == rhs.placement
  }

  var body: some View {
    HStack(spacing: 0) {
      Button { actions.open(row) } label: { content }
        .buttonStyle(ArdiaPressStyle(.row, highlighted: highlighted))
        .containerShape(.rect(cornerRadius: RowMetrics.corner))
        .contextMenu { menu }
        .accessibilityHint(hint)
      if case .currentPage(let url, _) = row.kind {
        Button("Copy Link", systemImage: "link") { actions.copyLink(url) }
          .labelStyle(.iconOnly)
          .font(.system(size: RowMetrics.trailingGlyph))
          .foregroundStyle(ink(SearchInk.rowIcon))
          .frame(width: RowMetrics.trailingSlot, height: HitTarget.minimum)
          .contentShape(.rect)
          .buttonStyle(.ardiaGlyphOnGlass)
          .padding(.trailing, placement.accessoryInset)
      }
    }
  }

  private var isBrowseForMe: Bool {
    if case .browseForMe = row.kind { return true }
    return false
  }

  private var trailingInset: CGFloat {
    switch row.kind {
    case .browseForMe, .macTab: placement.accessoryInset
    case .currentPage: Spacing.hairline
    case .query, .page, .calculator, .paste, .settings: placement.textTrailing
    }
  }

  private var isHistoryRow: Bool {
    guard typedPrefix == nil else { return false }
    switch row.kind {
    case .query(_, _, _, let remembered): return remembered
    case .page: return true
    default: return false
    }
  }

  private var content: some View {
    SearchRowLabel(
      title: titleText,
      detail: isBrowseForMe ? nil : row.detail,
      symbol: row.symbol,
      pageURL: row.pageURL,
      incognito: incognito,
      wraps: wraps,
      isAction: isBrowseForMe,
      faded: isHistoryRow,
      leadingInset: placement.leadingInset,
      trailingInset: trailingInset,
      trailing: trailing
    )
    .accessibilityLabel(accessibilityLabel)
  }

  @ViewBuilder
  private var trailing: some View {
    switch row.kind {
    case .browseForMe:
      Image(systemName: "arrow.forward")
        .textRole(.supporting)
        .fontWeight(.semibold)
        .foregroundStyle(ink(BadgeTone.accent.ink))
        .frame(width: RowMetrics.trailingSlot)
        .accessibilityHidden(true)
    case .macTab(_, _, let device):
      Image(systemName: "laptopcomputer")
        .font(.system(size: RowMetrics.trailingGlyph))
        .symbolRenderingMode(.monochrome)
        .foregroundStyle(ink(SearchInk.rowIcon))
        .frame(width: RowMetrics.trailingSlot)
        .accessibilityLabel(device)
    case .currentPage:
      Image(systemName: placement.fieldBelow ? "arrow.down.backward" : "arrow.up.backward")
        .font(.system(size: RowMetrics.trailingGlyph))
        .foregroundStyle(ink(SearchInk.rowIcon))
        .accessibilityHidden(true)
    default:
      EmptyView()
    }
  }

  private var titleText: Text {
    let title = row.title
    guard let prefix = typedPrefix else { return Text(title) }
    let head = String(title.prefix(prefix))
    let tail = String(title.dropFirst(prefix))
    return Text("\(Text(head).foregroundStyle(ink(SearchInk.secondary)))\(Text(tail))")
  }

  private func ink(_ role: SchemeColor) -> Color {
    SearchInk.color(role, scheme: scheme, incognito: incognito)
  }

  private var accessibilityLabel: String {
    switch row.kind {
    case .currentPage(_, let title): "Edit " + (title.isEmpty ? row.title : title)
    case .macTab(_, _, let device): row.title + ", " + device
    default: [row.title, row.detail].compactMap(\.self).joined(separator: ", ")
    }
  }

  private var hint: String {
    if isBrowseForMe { return "Searches the web and summarizes what it finds." }
    if case .currentPage = row.kind { return "Puts this page’s address in the search field." }
    return ""
  }

  @ViewBuilder
  private var menu: some View {
    switch row.kind {
    case .query(let text, _, _, let remembered):
      if incognito {
        Button("Search in New Tab", systemImage: "square.on.square") { actions.openOtherSide(row) }
      } else {
        Button("Search in Incognito Tab", systemImage: "eyes") { actions.openOtherSide(row) }
      }
      if remembered {
        Button("Delete", systemImage: "trash", role: .destructive) { actions.delete(text) }
      }
    case .page(let url, _, _), .macTab(let url, _, _), .currentPage(let url, _):
      if incognito {
        Button("Open in New Tab", systemImage: "square.on.square") { actions.openOtherSide(row) }
      } else {
        Button("Open in Incognito Tab", systemImage: "eyes") { actions.openOtherSide(row) }
      }
      Button("Copy Link", systemImage: "link") { actions.copyLink(url) }
      Button("Share", systemImage: "square.and.arrow.up") { actions.share(url) }
    case .calculator(_, let value):
      Button("Copy", systemImage: "doc.on.doc") { actions.copyValue(value) }
    case .paste, .browseForMe, .settings:
      EmptyView()
    }
  }
}

struct SearchRowLabel<Trailing: View>: View {
  let title: Text
  let detail: String?
  let symbol: String?
  let pageURL: String?
  let incognito: Bool
  let wraps: Bool
  var isAction = false
  var faded = false
  let leadingInset: CGFloat
  let trailingInset: CGFloat
  let trailing: Trailing

  @Environment(\.colorScheme) private var scheme

  var body: some View {
    HStack(alignment: .center, spacing: RowMetrics.spacing) {
      leading
        .frame(width: RowMetrics.leading, height: RowMetrics.leading)
      HStack(alignment: .firstTextBaseline, spacing: Spacing.tight) {
        title
          .textRole(isAction ? .label : .body)
          .foregroundStyle(ink(faded ? SearchInk.secondary : SearchInk.primary))
          .lineLimit(wraps ? 3 : 1)
        if let detail {
          Text(detail)
            .textRole(.supporting)
            .foregroundStyle(ink(faded ? SearchInk.tertiary : SearchInk.secondary))
            .lineLimit(wraps ? 3 : 1)
        }
      }
      .frame(maxWidth: .infinity, alignment: .leading)
      trailing
    }
    .padding(.leading, leadingInset)
    .padding(.trailing, trailingInset)
    .padding(.vertical, RowMetrics.verticalInset)
    .frame(minHeight: RowMetrics.minHeight)
    .contentShape(.rect)
    .accessibilityElement(children: .combine)
  }

  @ViewBuilder
  private var leading: some View {
    if isAction, let symbol {
      Image(systemName: symbol)
        .font(.system(size: RowMetrics.symbolSize, weight: .semibold))
        .foregroundStyle(ink(BadgeTone.accent.ink))
        .frame(width: RowMetrics.leading, height: RowMetrics.leading)
        .padding(Spacing.hairline)
        .background(ink(BadgeTone.accent.fill), in: .circle)
        .accessibilityHidden(true)
    } else if let symbol {
      Image(systemName: symbol)
        .font(.system(size: RowMetrics.symbolSize))
        .symbolRenderingMode(.monochrome)
        .foregroundStyle(ink(SearchInk.rowIcon))
        .accessibilityHidden(true)
    } else {
      Favicon(image: nil, pageURL: pageURL, isPrivate: incognito, size: FaviconSize.row)
    }
  }

  private func ink(_ role: SchemeColor) -> Color {
    SearchInk.color(role, scheme: scheme, incognito: incognito)
  }
}
