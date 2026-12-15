#if os(iOS)
  import ArdiaDesign
  import SwiftUI

  struct WidgetGallery: View {
    var body: some View {
      ScrollView {
        VStack(spacing: Spacing.medium) {
          HStack(spacing: Spacing.medium) {
            tile(width: 158, height: 158) {
              SearchWidgetContent(size: .small, showsBackground: true, key: nil)
            } background: {
              WidgetBackdrop(color: "plum")
            }
            tile(width: 158, height: 158) {
              SearchWidgetContent(size: .small, showsBackground: false, key: nil)
            } background: {
              WidgetPalette.plainBackground
            }
          }
          tile(width: 338, height: 158) {
            SearchWidgetContent(size: .medium, showsBackground: true, key: nil)
          } background: {
            WidgetBackdrop(color: "plum")
          }
          tile(width: 338, height: 158) {
            MacTabsWidgetContent(snapshot: SystemDemo.macTabs, size: .medium, key: nil)
          } background: {
            WidgetPalette.plainBackground
          }
          tile(width: 338, height: 354) {
            MacTabsWidgetContent(snapshot: SystemDemo.macTabs, size: .large, key: nil)
          } background: {
            WidgetPalette.plainBackground
          }
          tile(width: 338, height: 158) {
            MacTabsWidgetContent(snapshot: .empty, size: .medium, key: nil)
          } background: {
            WidgetPalette.plainBackground
          }
          HStack(spacing: Spacing.medium) {
            tile(width: 158, height: 158) {
              RecentTabsWidgetContent(snapshot: SystemDemo.phoneTabs, size: .small, key: nil)
            } background: {
              WidgetPalette.plainBackground
            }
            tile(width: 158, height: 158) {
              RecentTabsWidgetContent(snapshot: .empty, size: .small, key: nil)
            } background: {
              WidgetPalette.plainBackground
            }
          }
          tile(width: 338, height: 158) {
            RecentTabsWidgetContent(snapshot: SystemDemo.phoneTabs, size: .medium, key: nil)
          } background: {
            WidgetPalette.plainBackground
          }
          tile(width: 338, height: 158) {
            PinnedSitesWidgetContent(snapshot: SystemDemo.phoneTabs, key: nil)
          } background: {
            WidgetPalette.plainBackground
          }
          tile(width: 338, height: 158) {
            PinnedSitesWidgetContent(snapshot: .empty, key: nil)
          } background: {
            WidgetPalette.plainBackground
          }
        }
        .padding(.vertical, Spacing.large)
        .frame(maxWidth: .infinity)
      }
      .background(Color(uiColor: .systemGray5))
    }

    private func tile<Content: View, Background: View>(
      width: CGFloat,
      height: CGFloat,
      @ViewBuilder content: () -> Content,
      @ViewBuilder background: () -> Background
    ) -> some View {
      content()
        .padding(Spacing.page)
        .frame(width: width, height: height)
        .background { background() }
        .clipShape(.rect(cornerRadius: Radius.panel, style: .continuous))
        .containerShape(.rect(cornerRadius: Radius.panel, style: .continuous))
    }
  }

  struct LockScreenGallery: View {
    var body: some View {
      VStack(spacing: Spacing.large) {
        HStack(spacing: Spacing.large) {
          SearchLockScreenCircular(isVoice: false, key: nil).frame(width: 72, height: 72)
          SearchLockScreenCircular(isVoice: true, key: nil).frame(width: 72, height: 72)
        }
        SearchLockScreenRectangular(key: nil).frame(width: 172, height: 76)
        SearchLockScreenInline(key: nil)
        DownloadLockScreenView(
          attributes: DownloadActivityAttributes(downloadID: UUID().uuidString, title: "Report.pdf", site: "example.com"),
          state: DownloadActivityAttributes.ContentState(bytes: 3_400_000, total: 8_000_000),
          isStale: false
        )
        .padding(Spacing.page)
        .background(.regularMaterial, in: .rect(cornerRadius: Radius.panel, style: .continuous))
        .padding(.horizontal, Spacing.page)
      }
      .foregroundStyle(.white)
      .frame(maxWidth: .infinity, maxHeight: .infinity)
      .background(LinearGradient(colors: [Color(systemHex: 0x30304A), Color(systemHex: 0x101018)], startPoint: .top, endPoint: .bottom))
      .environment(\.colorScheme, .dark)
    }
  }
#endif
