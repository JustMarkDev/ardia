import ArdiaDesign
import ArdiaShell
import SwiftUI

struct StartShelves: View {
  let sections: [StartSection]
  let items: [StartSection: [StartShelfItem]]
  let sideInset: CGFloat
  let open: (StartSection, StartShelfItem) -> Void
  let seeAll: (StartSection) -> Void

  var body: some View {
    VStack(alignment: .leading, spacing: Spacing.large) {
      ForEach(sections) { section in
        VStack(alignment: .leading, spacing: Spacing.tight) {
          StartShelfHeader(section: section) { seeAll(section) }
            .padding(.horizontal, sideInset)
          shelf(section, items: items[section] ?? [])
        }
      }
    }
  }

  @ViewBuilder
  private func shelf(_ section: StartSection, items: [StartShelfItem]) -> some View {
    switch section {
    case .readingList:
      StartShelfStrip(items: items, sideInset: sideInset) { item in
        StartArticleCard(item: item)
      } open: { open(section, $0) }
    case .bookmarks:
      StartShelfStrip(items: items, sideInset: sideInset) { item in
        StartBookmarkTile(item: item)
      } open: { open(section, $0) }
    case .history:
      StartHistoryPanel(items: items) { open(section, $0) }
        .padding(.horizontal, sideInset)
    }
  }
}

struct StartShelfHeader: View {
  let section: StartSection
  let seeAll: () -> Void

  var body: some View {
    HStack(alignment: .firstTextBaseline) {
      Label(section.title, systemImage: section.systemImage)
        .textRole(.label)
        .foregroundStyle(.primary)
        .accessibilityAddTraits(.isHeader)
      Spacer(minLength: Spacing.small)
      Button(action: seeAll) {
        Text("See All")
          .textRole(.supporting)
          .fontWeight(.medium)
          .foregroundStyle(.primary)
          .frame(minHeight: HitTarget.minimum)
      }
      .buttonStyle(.ardiaGlyphOnGlass)
      .accessibilityLabel(Text("See All \(section.title)"))
    }
  }
}

struct StartShelfStrip<Card: View>: View {
  let items: [StartShelfItem]
  let sideInset: CGFloat
  @ViewBuilder let card: (StartShelfItem) -> Card
  let open: (StartShelfItem) -> Void

  var body: some View {
    ScrollView(.horizontal) {
      LazyHStack(alignment: .top, spacing: Spacing.small) {
        ForEach(items) { item in
          Button { open(item) } label: { card(item) }
            .buttonStyle(.ardiaFilled)
            .draggableLink(item.url)
            .accessibilityLabel(Text(item.host.isEmpty ? item.displayTitle : "\(item.displayTitle), \(item.host)"))
        }
      }
      .scrollTargetLayout()
    }
    .scrollIndicators(.hidden)
    .scrollClipDisabled()
    .scrollTargetBehavior(.viewAligned)
    .contentMargins(.horizontal, sideInset, for: .scrollContent)
  }
}

struct StartArticleCard: View {
  let item: StartShelfItem

  @Environment(\.glassClarity) private var clarity
  @ScaledMetric(relativeTo: .subheadline) private var width: CGFloat = StartShelfLayout.articleWidth
  @ScaledMetric(relativeTo: .subheadline) private var favicon: CGFloat = StartShelfLayout.faviconSize

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Radius.card, style: .continuous)
    VStack(alignment: .leading, spacing: Spacing.tight) {
      Favicon(image: nil, pageURL: item.url, size: favicon)
      Text(item.displayTitle)
        .textRole(.supporting)
        .fontWeight(.semibold)
        .foregroundStyle(.primary)
        .lineLimit(2, reservesSpace: true)
        .multilineTextAlignment(.leading)
      Text(item.host)
        .textRole(.tiny)
        .foregroundStyle(.secondary)
        .lineLimit(1)
    }
    .padding(Spacing.small)
    .frame(width: width, alignment: .leading)
    .contentShape(shape)
    .clarityGlass(clarity.glass, clarity: clarity, in: shape)
  }
}

struct StartBookmarkTile: View {
  let item: StartShelfItem

  @Environment(\.glassClarity) private var clarity
  @ScaledMetric(relativeTo: .caption) private var side: CGFloat = StartShelfLayout.tileSide
  @ScaledMetric(relativeTo: .caption) private var width: CGFloat = StartShelfLayout.tileWidth
  @ScaledMetric(relativeTo: .caption) private var favicon: CGFloat = StartShelfLayout.faviconSize

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Radius.card, style: .continuous)
    VStack(spacing: Spacing.hairline) {
      Favicon(image: nil, pageURL: item.url, size: favicon)
        .frame(width: side, height: side)
        .contentShape(shape)
        .clarityGlass(clarity.glass, clarity: clarity, in: shape)
      Text(item.displayTitle)
        .textRole(.tiny)
        .foregroundStyle(.primary)
        .lineLimit(1)
    }
    .frame(width: width)
  }
}

struct StartHistoryPanel: View {
  let items: [StartShelfItem]
  let open: (StartShelfItem) -> Void

  @Environment(\.glassClarity) private var clarity
  @ScaledMetric(relativeTo: .body) private var favicon: CGFloat = StartShelfLayout.faviconSize

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: Radius.panel, style: .continuous)
    VStack(spacing: 0) {
      ForEach(Array(items.enumerated()), id: \.element.id) { index, item in
        if index > 0 {
          Divider().padding(.leading, Spacing.small * 2 + favicon)
        }
        Button { open(item) } label: { row(item) }
          .buttonStyle(.ardiaRow)
      }
    }
    .containerShape(shape)
    .clipShape(shape)
    .clarityGlass(clarity.glass, clarity: clarity, in: shape)
  }

  private func row(_ item: StartShelfItem) -> some View {
    HStack(spacing: Spacing.small) {
      Favicon(image: nil, pageURL: item.url, size: favicon)
      Text(item.displayTitle)
        .textRole(.body)
        .foregroundStyle(.primary)
        .lineLimit(1)
        .frame(maxWidth: .infinity, alignment: .leading)
      if let date = item.date {
        Text(date, format: .relative(presentation: .named))
          .textRole(.caption)
          .foregroundStyle(.secondary)
          .lineLimit(1)
      }
    }
    .padding(.horizontal, Spacing.small)
    .frame(minHeight: HitTarget.minimum)
    .contentShape(.rect)
    .accessibilityElement(children: .combine)
  }
}
