import ArdiaDesign
import SwiftUI

nonisolated enum RowMetrics {
  static let minHeight = HitTarget.control
  static let tile = Spacing.section
  static let leadingInset = Spacing.small
  static let trailingInset: CGFloat = 10
}

nonisolated enum SymbolSlot {
  static let pointsPerSide: CGFloat = 0.78
}

nonisolated enum SearchInk {
  static let primary = ColorRoles.barInk
  static let secondary = ColorRoles.barSecondaryInk
  static let tertiary = ColorRoles.tertiaryInk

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
      Button { actions.open(row) } label: { content.containerShape(.rect(cornerRadius: Radius.row)) }
        .buttonStyle(ArdiaPressStyle(.row, highlighted: highlighted))
        .contextMenu { menu }
        .accessibilityHint(hint)
      if case .currentPage(let url, _) = row.kind {
        Button("Copy Link", systemImage: "link") { actions.copyLink(url) }
          .labelStyle(.iconOnly)
          .textRole(.supporting)
          .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
          .foregroundStyle(ink(.supporting))
          .frame(width: HitTarget.minimum, height: HitTarget.minimum)
          .contentShape(.rect)
          .buttonStyle(.ardiaGlyphOnGlass)
      }
    }
  }

  private var content: some View {
    let detail = supportingText
    return HStack(spacing: Spacing.small) {
      leading
        .frame(width: RowMetrics.tile, height: RowMetrics.tile)
        .background(ink(.field), in: .rect(cornerRadius: Radius.control, style: .continuous))
      VStack(alignment: .leading, spacing: Spacing.scale[2]) {
        titleText
          .textRole(row.queryText == nil ? .label : .body)
          .foregroundStyle(ink(.text))
          .lineLimit(wraps ? 3 : 1)
        if let detail {
          Text(detail)
            .textRole(.caption)
            .foregroundStyle(ink(.supporting))
            .lineLimit(wraps ? 3 : 1)
        }
      }
      .multilineTextAlignment(.leading)
      .frame(maxWidth: .infinity, alignment: .leading)
      trailing.dynamicTypeSize(...DynamicTypeSize.xxxLarge)
    }
    .padding(.leading, RowMetrics.leadingInset)
    .padding(.trailing, RowMetrics.trailingInset)
    .padding(.vertical, Spacing.hairline)
    .frame(minHeight: RowMetrics.minHeight)
    .contentShape(.rect)
    .accessibilityElement(children: .combine)
    .accessibilityLabel(accessibilityLabel(detail: detail))
  }

  @ViewBuilder
  private var leading: some View {
    if let symbol = row.symbol {
      Image(systemName: symbol)
        .textRole(.supporting)
        .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
        .foregroundStyle(ink(.supporting))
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
        .textRole(.supporting)
        .foregroundStyle(ink(.icon))
        .accessibilityLabel(device)
    case .currentPage:
      Image(systemName: "arrow.up.forward")
        .textRole(.supporting)
        .rotationEffect(.degrees(-90))
        .foregroundStyle(ink(.icon))
        .accessibilityHidden(true)
    default:
      EmptyView()
    }
  }

  private var supportingText: String? {
    switch row.kind {
    case .page(let url, let title, nil), .currentPage(let url, let title):
      guard !title.isEmpty, let host = Monogram.host(of: url), host != title else { return nil }
      return host
    case .macTab(_, _, let device):
      return device.isEmpty ? nil : device
    default:
      return row.detail
    }
  }

  private var titleText: Text {
    let title = row.title
    guard let prefix = typedPrefix else { return Text(title) }
    let head = String(title.prefix(prefix))
    let tail = String(title.dropFirst(prefix))
    return Text("\(Text(head).foregroundStyle(ink(.supporting)))\(Text(tail).font(TextRole.label.font))")
  }

  private func ink(_ role: SemanticColor) -> Color {
    SearchInk.color(role.scheme, scheme: scheme, incognito: incognito)
  }

  private func accessibilityLabel(detail: String?) -> String {
    let label = [row.title, detail].compactMap(\.self).joined(separator: ", ")
    if case .currentPage = row.kind { return "Edit " + label }
    return label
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
