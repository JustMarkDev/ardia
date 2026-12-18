#if os(iOS)
  import ArdiaDesign
  import SwiftUI
  import WidgetKit

  public struct MacTabsWidgetContent: View {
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
      rows.dynamicTypeSize(...DynamicTypeSize.xxLarge)
    }

    @ViewBuilder
    private var rows: some View {
      if !snapshot.isSyncEnabled {
        MacTabsEmptyView(
          title: "Sync With Your Mac",
          message: "See the tabs you have open in Ardia on your Mac.",
          symbol: "laptopcomputer.and.iphone",
          size: size
        )
        .widgetURL(SystemLink.macTabs.url(signedWith: key))
      } else if snapshot.macTabs.allSatisfy(\.tabs.isEmpty) {
        MacTabsEmptyView(
          title: "No Tabs Open on Your Mac",
          message: "Tabs you open in Ardia on your Mac show up here.",
          symbol: "laptopcomputer",
          size: size
        )
        .widgetURL(SystemLink.macTabs.url(signedWith: key))
      } else {
        VStack(alignment: .leading, spacing: 10) {
          ForEach(MacTabsLayout.sections(snapshot, size: size, roomyType: typeSize <= .large)) { section in
            header(for: section.device)
            ForEach(section.tabs) { tab in
              if let destination = MacTabsLayout.link(for: tab, key: key) {
                Link(destination: destination) { MacTabRow(tab: tab) }
              }
            }
          }
          Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
      }
    }

    @ViewBuilder
    private func header(for device: SystemMac) -> some View {
      let label = HStack(spacing: 5) {
        Image(systemName: device.symbol)
          .textRole(.tiny).fontWeight(.semibold)
        Text(verbatim: device.name)
          .textRole(.tiny).fontWeight(.semibold)
          .lineLimit(1)
        Spacer(minLength: 0)
        ArdiaLogoMark(outline: false)
          .frame(width: 18, height: 14)
      }
      .foregroundStyle(WidgetPalette.accent)
      .widgetAccentable()
      if let destination = SystemLink.macTabs.url(signedWith: key) {
        Link(destination: destination) { label }
      } else {
        label
      }
    }
  }
#endif
