#if os(iOS)
  import ArdiaDesign
  import SwiftUI
  import WidgetKit

  public struct PinnedSitesWidgetContent: View {
    public var snapshot: SystemSnapshot
    public var key: LinkKey?

    public init(snapshot: SystemSnapshot, key: LinkKey?) {
      self.snapshot = snapshot
      self.key = key
    }

    private let columns = Array(repeating: GridItem(.flexible(), spacing: Spacing.tight, alignment: .top), count: 4)

    public var body: some View {
      Group {
        if !snapshot.isSyncEnabled {
          MacTabsEmptyView(title: "Sync With Your Mac", message: nil, symbol: "pin", size: .medium)
            .widgetURL(SystemLink.macTabs.url(signedWith: key))
        } else if snapshot.pinnedSites.isEmpty {
          MacTabsEmptyView(title: "No Pinned Sites", message: nil, symbol: "pin", size: .medium)
            .widgetURL(SystemLink.macTabs.url(signedWith: key))
        } else {
          LazyVGrid(columns: columns, spacing: 10) {
            ForEach(snapshot.pinnedSites.prefix(SystemSnapshot.pinnedSiteLimit)) { site in
              if let destination = MacTabsLayout.link(for: site, key: key) {
                Link(destination: destination) { cell(site) }
              }
            }
          }
          .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        }
      }
      .dynamicTypeSize(...DynamicTypeSize.large)
    }

    private func cell(_ site: SystemTab) -> some View {
      VStack(spacing: Spacing.hairline) {
        SiteTile(tab: site, side: 40)
        Text(verbatim: site.displayTitle)
          .textRole(.badge).fontWeight(.regular)
          .foregroundStyle(.secondary)
          .lineLimit(1)
          .privacySensitive()
      }
      .frame(maxWidth: .infinity)
      .contentShape(.rect)
      .accessibilityElement(children: .ignore)
      .accessibilityLabel(Text(verbatim: site.displayTitle))
    }
  }
#endif
