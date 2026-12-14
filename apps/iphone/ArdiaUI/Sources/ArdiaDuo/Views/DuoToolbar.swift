#if canImport(UIKit)
import ArdiaDesign
import ArdiaShell
import ArdiaWeb
import SwiftUI

struct DuoToolbar: View {
  let core: CoreTab?
  let session: WebSession
  let width: CGFloat
  let showsAddress: Bool
  let sidebarShown: Bool
  let toggleSidebar: () -> Void
  @Environment(AppModel.self) private var model
  @Environment(\.glassClarity) private var clarity
  @Environment(\.dynamicTypeSize) private var dynamicTypeSize

  var body: some View {
    let tab = core.map { session.tab(for: $0) }
    let page = tab?.state
    let incognito = core?.isPrivate ?? model.isIncognito
    GlassEffectContainer(spacing: DuoMetrics.toolbarGap) {
      HStack(spacing: DuoMetrics.toolbarGap) {
        round("Back", symbol: "chevron.left", enabled: page?.canGoBack ?? false, incognito: incognito) { tab?.goBack() }
        round("Forward", symbol: "chevron.right", enabled: page?.canGoForward ?? false, incognito: incognito) { tab?.goForward() }
        if page?.isLoading == true {
          round("Stop Loading", symbol: "xmark", enabled: true, incognito: incognito) { tab?.stopLoading() }
        } else {
          round("Reload", symbol: "arrow.clockwise", enabled: tab != nil, incognito: incognito) { tab?.reload() }
        }
        Spacer(minLength: DuoMetrics.toolbarGap)
        if showsAddress {
          DuoAddressField(page: page, incognito: incognito, leading: sidebarToggle, layout: .toolbar, edit: editAddress)
            .frame(maxWidth: DuoMetrics.toolbarLayout(width: width).addressMaxWidth)
            .opacity(sidebarShown ? 0 : 1)
            .allowsHitTesting(!sidebarShown)
            .accessibilityHidden(sidebarShown)
          Spacer(minLength: DuoMetrics.toolbarGap)
        }
        round("Share", symbol: "square.and.arrow.up", enabled: page?.shareableURL != nil, incognito: incognito) {
          guard let url = page?.shareableURL else { return }
          model.send(.present(.share(url: url.absoluteString)))
        }
        round("Page Menu", symbol: "ellipsis", enabled: tab != nil, incognito: incognito) {
          model.present(.pageMenu, from: .pageMenu)
        }
        .presentationSource(.pageMenu)
      }
      .padding(.horizontal, DuoMetrics.toolbarInset)
      .frame(maxHeight: .infinity)
    }
    .incognitoGlassScheme(incognito)
    .dynamicTypeSize(...DynamicTypeSize.accessibility1)
  }

  private var sidebarToggle: some View {
    Button(sidebarShown ? "Hide Sidebar" : "Show Sidebar", systemImage: "sidebar.left", action: toggleSidebar)
      .labelStyle(.iconOnly)
      .font(.system(size: DuoMetrics.sidebarGlyph, weight: .medium))
      .frame(width: DuoMetrics.addressSidebarButton, height: DuoMetrics.addressHeight)
      .contentShape(.rect)
      .buttonStyle(.ardiaGlyphOnGlass)
  }

  private func editAddress() {
    guard let core else {
      model.send(.openSearch(SearchSession(anchor: nil, incognito: model.isIncognito)))
      return
    }
    let url = session.existingTab(core.id)?.state.url?.absoluteString ?? core.url
    model.send(.openSearch(SearchSession(anchor: .address, query: url, incognito: core.isPrivate)))
  }

  private func round(_ label: String, symbol: String, enabled: Bool, incognito: Bool, action: @escaping () -> Void) -> some View {
    Button(action: action) {
      Image(systemName: symbol)
        .font(.system(size: DuoMetrics.toolbarGlyph, weight: .medium))
        .foregroundStyle(enabled ? .primary : .tertiary)
        .frame(width: DuoMetrics.toolbarButton, height: DuoMetrics.toolbarButton)
        .contentShape(.circle)
    }
    .buttonStyle(.ardiaGlyphOnGlass)
    .disabled(!enabled)
    .clarityGlass(GlassTokens.glass(clarity: clarity, interactive: enabled, tint: nil, incognito: incognito), clarity: clarity, in: .circle)
    .accessibilityLabel(label)
  }
}

struct DuoAddressField<Leading: View>: View {
  enum Layout {
    case toolbar
    case sidebar
  }

  let page: PageState?
  let incognito: Bool
  let leading: Leading
  let layout: Layout
  let edit: () -> Void
  @Environment(\.glassClarity) private var clarity

  var body: some View {
    HStack(spacing: layout == .toolbar ? DuoMetrics.addressGap : 0) {
      leading
      Button(action: edit) {
        HStack(spacing: Spacing.hairline + 2) {
          if let page {
            if page.shownSecurity == .notSecure {
              Image(systemName: "exclamationmark.triangle.fill").font(.system(size: FaviconSize.bar - 3))
            }
            Text(page.barHost.isEmpty ? DuoTabTitle.newTab : page.barHost)
              .fixedFont(.barHost)
              .lineLimit(1)
          } else {
            Image(systemName: "plus").font(.system(size: FaviconSize.bar - 2, weight: .medium))
            Text(DuoTabTitle.newTab).fixedFont(.barHost).lineLimit(1)
          }
        }
        .foregroundStyle(page == nil ? .secondary : .primary)
        .frame(maxWidth: layout == .sidebar ? .infinity : nil, alignment: .leading)
        .frame(height: height)
        .padding(.horizontal, layout == .sidebar ? DuoMetrics.sidebarFieldPadding : 0)
        .contentShape(.rect)
      }
      .buttonStyle(.ardiaGlyphOnGlass)
      .accessibilityLabel(page.map { $0.barHost.isEmpty ? DuoTabTitle.newTab : $0.spokenAddress } ?? DuoTabTitle.newTab)
      .accessibilityHint("Edits the address.")
    }
    .padding(.leading, layout == .toolbar ? DuoMetrics.addressLead - DuoMetrics.addressSidebarInset : 0)
    .padding(.trailing, layout == .toolbar ? DuoMetrics.addressTrail : 0)
    .frame(height: height)
    .clarityGlass(glass, clarity: clarity, in: shape)
  }

  private var height: CGFloat { layout == .toolbar ? DuoMetrics.addressHeight : DuoMetrics.sidebarFieldHeight }

  private var shape: AnyShape {
    layout == .toolbar ? AnyShape(.capsule) : AnyShape(.rect(cornerRadius: Radius.field, style: .continuous))
  }

  private var glass: Glass {
    GlassTokens.glass(clarity: clarity, interactive: true, tint: nil, incognito: incognito)
  }
}
#endif
