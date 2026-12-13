import ArdiaDesign
import SwiftUI

nonisolated enum RowMetrics {
  static let minHeight: CGFloat = 51
  static let spacing: CGFloat = 9
  static let leadingInset: CGFloat = 23.5
  static let trailingInset: CGFloat = 10
  static let verticalInset: CGFloat = 10
  static let corner: CGFloat = 12
  static let leading: CGFloat = 20
  static let symbolSize: CGFloat = 19 * SymbolSlot.pointsPerSide
  static let trailingGlyph: CGFloat = 15
}

nonisolated enum SymbolSlot {
  static let pointsPerSide: CGFloat = 0.78
}

nonisolated enum SearchInk {
  static let primary = ColorRoles.barInk
  static let secondary = ColorRoles.barSecondaryInk
  static let tertiary = SchemeColor(light: RGBA(.black, alpha: 0.3), dark: RGBA(.white, alpha: 0.3))
  static let rowIcon = ColorRoles.rowIconInk

  static func color(_ role: SchemeColor, scheme: ColorScheme, incognito: Bool) -> Color {
    role.resolved(for: incognito ? .dark : scheme).color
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
  let actions: SearchRowActions

  @Environment(\.colorScheme) private var scheme

  nonisolated static func == (lhs: SearchRowView, rhs: SearchRowView) -> Bool {
    lhs.row == rhs.row && lhs.typedPrefix == rhs.typedPrefix && lhs.incognito == rhs.incognito
      && lhs.highlighted == rhs.highlighted && lhs.wraps == rhs.wraps
  }

  var body: some View {
    HStack(spacing: 0) {
      Button { actions.open(row) } label: { content.containerShape(.rect(cornerRadius: RowMetrics.corner)) }
        .buttonStyle(ArdiaPressStyle(.row, highlighted: highlighted))
        .contextMenu { menu }
        .accessibilityHint(hint)
      if case .currentPage(let url, _) = row.kind {
        Button("Copy Link", systemImage: "link") { actions.copyLink(url) }
          .labelStyle(.iconOnly)
          .font(.system(size: RowMetrics.trailingGlyph))
          .foregroundStyle(.secondary)
          .frame(width: HitTarget.minimum, height: HitTarget.minimum)
          .contentShape(.rect)
          .buttonStyle(.plain)
      }
    }
  }

  private var content: some View {
    HStack(alignment: .center, spacing: RowMetrics.spacing) {
      leading
        .frame(width: RowMetrics.leading, height: RowMetrics.leading)
      HStack(alignment: .firstTextBaseline, spacing: 8) {
        titleText
          .font(.body)
          .foregroundStyle(ink(SearchInk.primary))
          .lineLimit(wraps ? 3 : 1)
        if let detail = row.detail {
          Text(detail)
            .font(.subheadline)
            .foregroundStyle(ink(SearchInk.secondary))
            .lineLimit(wraps ? 3 : 1)
        }
      }
      .frame(maxWidth: .infinity, alignment: .leading)
      trailing
    }
    .padding(.leading, RowMetrics.leadingInset)
    .padding(.trailing, RowMetrics.trailingInset)
    .padding(.vertical, RowMetrics.verticalInset)
    .frame(minHeight: RowMetrics.minHeight)
    .contentShape(.rect)
    .accessibilityElement(children: .combine)
    .accessibilityLabel(accessibilityLabel)
  }

  @ViewBuilder
  private var leading: some View {
    if let symbol = row.symbol {
      Image(systemName: symbol)
        .font(.system(size: RowMetrics.symbolSize))
        .foregroundStyle(ink(SearchInk.rowIcon))
        .accessibilityHidden(true)
    } else {
      Favicon(image: nil, pageURL: row.pageURL, size: FaviconSize.row)
    }
  }

  @ViewBuilder
  private var trailing: some View {
    switch row.kind {
    case .macTab(_, _, let device):
      Image(systemName: "laptopcomputer")
        .font(.system(size: RowMetrics.trailingGlyph))
        .foregroundStyle(.tertiary)
        .accessibilityLabel(device)
    case .currentPage:
      Image(systemName: "arrow.up.forward")
        .font(.system(size: RowMetrics.trailingGlyph))
        .rotationEffect(.degrees(-90))
        .foregroundStyle(.tertiary)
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
    case .paste, .browseForMe:
      EmptyView()
    }
  }
}
