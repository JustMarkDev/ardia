#if os(iOS)
  import ArdiaDesign
  import SwiftUI
  import WidgetKit

  public struct RecentTabsWidgetContent: View {
    public var snapshot: SystemSnapshot
    public var size: SystemWidgetSize
    public var key: LinkKey?

    @Environment(\.dynamicTypeSize) private var typeSize

    public init(snapshot: SystemSnapshot, size: SystemWidgetSize, key: LinkKey?) {
      self.snapshot = snapshot
      self.size = size
      self.key = key
    }

    public var body: some View {
      content.dynamicTypeSize(...DynamicTypeSize.xxLarge)
    }

    @ViewBuilder
    private var content: some View {
      if let first = snapshot.recentTabs.first {
        if size == .small {
          latest(first)
            .widgetURL(Self.link(for: first, key: key))
        } else {
          list
        }
      } else {
        MacTabsEmptyView(title: "No Recent Tabs", message: nil, symbol: "square.on.square", size: size)
          .widgetURL(SystemLink.search(query: nil).url(signedWith: key))
      }
    }

    private func latest(_ tab: SystemTab) -> some View {
      VStack(alignment: .leading, spacing: 0) {
        HStack(alignment: .top) {
          SiteTile(tab: tab, side: 32)
          Spacer(minLength: 0)
          ArdiaLogoMark(outline: false)
            .frame(width: 18, height: 14)
        }
        Spacer(minLength: Spacing.tight)
        Text(verbatim: tab.displayTitle)
          .textRole(.supporting).fontWeight(.semibold)
          .foregroundStyle(.primary)
          .lineLimit(3)
          .privacySensitive()
        if let host = tab.host {
          Text(verbatim: host)
            .textRole(.tiny).fontWeight(.regular)
            .foregroundStyle(.secondary)
            .lineLimit(1)
            .privacySensitive()
        }
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
      .accessibilityElement(children: .combine)
    }

    private var list: some View {
      VStack(alignment: .leading, spacing: 10) {
        HStack(spacing: 5) {
          Image(systemName: "square.on.square")
            .textRole(.tiny).fontWeight(.semibold)
          Text("Recent Tabs")
            .textRole(.tiny).fontWeight(.semibold)
            .lineLimit(1)
          Spacer(minLength: 0)
          ArdiaLogoMark(outline: false)
            .frame(width: 18, height: 14)
        }
        .foregroundStyle(WidgetPalette.accent)
        .widgetAccentable()
        ForEach(snapshot.recentTabs.prefix(MacTabsLayout.rowLimit(size: size, roomyType: typeSize <= .large))) { tab in
          if let destination = Self.link(for: tab, key: key) {
            Link(destination: destination) { MacTabRow(tab: tab) }
          }
        }
        Spacer(minLength: 0)
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    static func link(for tab: SystemTab, key: LinkKey?) -> URL? {
      guard let id = tab.tabID else { return SystemLink.search(query: nil).url(signedWith: key) }
      return SystemLink.tab(id: id).url(signedWith: key)
    }
  }
#endif
