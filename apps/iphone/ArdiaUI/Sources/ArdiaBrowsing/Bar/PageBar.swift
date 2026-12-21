#if canImport(UIKit)
import ArdiaDesign
import ArdiaShell
import ArdiaWeb
import SwiftUI

struct BarActions {
  var openDeck: () -> Void
  var newTab: () -> Void
  var newIncognitoTab: () -> Void
  var editAddress: () -> Void
  var pageMenu: () -> Void
  var expand: () -> Void
  var copyLink: () -> Void
  var share: () -> Void
  var pasteAndGo: () -> Void
  var reload: () -> Void
  var selectTab: (String) -> Void
  var closeTab: () -> Void
  var goBack: () -> Void
  var goForward: () -> Void
  var openDownloads: () -> Void
  var previousTab: () -> Void
  var nextTab: () -> Void
}

struct RecentTab: Identifiable, Hashable {
  let id: String
  let title: String
  let isPrivate: Bool
}

struct PageBar: View {
  let geometry: BarGeometry
  let page: PageState
  let presentation: BarPresentation
  let pillShift: CGFloat
  let tabCount: Int
  let recentTabs: [RecentTab]
  let tint: RGBA?
  let lineColor: RGB
  let hiddenAnchor: SearchAnchorID?
  let downloads: DownloadCenter
  let actions: BarActions
  @Binding var pillWidth: CGFloat

  @Environment(\.searchMorphNamespace) private var morph
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.glassClarity) private var clarity
  @Environment(\.deckTransition) private var deckTransition
  @State private var labelWidth: CGFloat = 100
  @State private var labelSlot: CGFloat = 200

  private var fold: CGFloat { presentation == .folded ? 1 : 0 }
  private var hidden: Bool { presentation == .hidden }
  private var incognito: Bool { page.isPrivate }
  private var showsForward: Bool { page.canGoForward }

  var body: some View {
    PullGlassContainer(gap: geometry.gap) {
      ZStack {
        if presentation == .expanded {
          row
            .transition(.opacity)
        }
        if reduceMotion {
          addressShape
            .id(presentation == .folded)
            .transition(.opacity)
        } else {
          addressShape
        }
      }
    }
    .frame(width: geometry.screen.width, height: geometry.screen.height, alignment: .topLeading)
    .offset(y: hidden ? 30 : 0)
    .opacity(hidden ? 0 : 1)
    .allowsHitTesting(!hidden)
    .accessibilityHidden(hidden)
    .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: presentation)
    .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: showsForward)
    .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: pillShift)
    .incognitoGlassScheme(incognito)
  }

  private var anchorTint: RGBA? { incognito ? nil : tint }

  private var glass: Glass {
    GlassTokens.glass(clarity: clarity, interactive: !isDeckMoving, tint: tint, incognito: incognito)
  }

  private var isDeckMoving: Bool {
    guard let phase = deckTransition?.phase else { return false }
    return phase != .idle
  }

  private var row: some View {
    let nav = geometry.navButton(forward: showsForward)
    let tabs = geometry.tabsButton
    return ZStack {
      navButton
        .frame(width: nav.width, height: geometry.control)
        .overlay(alignment: .leading) {
          PullGhost(fold: fold) { bar in
            PullLeadingGhost(spaces: bar.spaces)
              .frame(width: geometry.control, height: geometry.control)
          }
        }
        .clipShape(.capsule)
        .materializedGlass(true, glass, in: .capsule, clarity: clarity)
        .position(x: nav.midX, y: nav.midY)
      tabsButton
        .frame(width: tabs.width, height: geometry.control)
        .overlay {
          PullGhost(fold: fold) { _ in
            Image(systemName: "plus")
              .font(.system(size: BarGlyph.deckGhost, weight: .medium))
              .frame(width: geometry.control, height: geometry.control)
          }
        }
        .handedOff(hiddenAnchor == .barPlus)
        .materializedGlass(true, glass, in: .circle, handedOff: hiddenAnchor == .barPlus, clarity: clarity)
        .searchAnchor(.barPlus, shape: .circle, glyph: .symbol("plus"), tint: anchorTint)
        .modifier(MorphID(id: .barPlus, namespace: morph))
        .position(x: tabs.midX, y: tabs.midY)
    }
    .frame(width: geometry.screen.width, height: geometry.screen.height)
  }

  private var tabsButton: some View {
    Button(action: actions.openDeck) {
      TabCountGlyph(count: tabCount)
        .foregroundStyle(.primary)
        .frame(width: geometry.control, height: geometry.control)
        .contentShape(.rect)
        .opacity(1 - fold)
        .modifier(PullGlyphs())
    }
    .buttonStyle(.ardiaGlyphOnGlass)
    .roundMenuPreview()
    .contextMenu { tabsMenu }
    .accessibilityLabel(String(localized: "Tabs"))
    .accessibilityShowsLargeContentViewer {
      Label(String(localized: "Tabs"), systemImage: "square.on.square")
    }
    .accessibilityValue(tabCount == 1 ? String(localized: "1 tab") : String(localized: "\(tabCount) tabs"))
    .accessibilityHint(String(localized: "Touch and hold for tab options."))
    .accessibilityAction(named: String(localized: "New Tab"), actions.newTab)
    .accessibilityAction(named: String(localized: "Previous Tab"), actions.previousTab)
    .accessibilityAction(named: String(localized: "Next Tab"), actions.nextTab)
  }

  @ViewBuilder
  private var tabsMenu: some View {
    Button(String(localized: "New Tab"), systemImage: "plus", action: actions.newTab)
    Button(String(localized: "New Incognito Tab"), systemImage: "eyes", action: actions.newIncognitoTab)
    if !recentTabs.isEmpty {
      Divider()
      ForEach(recentTabs) { tab in
        Button(tab.title, systemImage: tab.isPrivate ? "eyes" : "globe") { actions.selectTab(tab.id) }
      }
    }
    Divider()
    Button(String(localized: "Close Tab"), systemImage: "xmark", role: .destructive, action: actions.closeTab)
  }

  private var addressCapsule: some View {
    HStack(spacing: 0) {
      Button(action: actions.editAddress) {
        HStack(spacing: 0) {
          Image(systemName: "magnifyingglass")
            .font(.system(size: BarGlyph.search, weight: .medium))
            .frame(width: geometry.control, height: geometry.control)
            .opacity(1 - fold)
          Color.clear
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { labelSlot = $0 }
            .frame(maxWidth: .infinity, minHeight: geometry.control)
        }
        .contentShape(.rect)
      }
      .buttonStyle(.ardiaGlyphOnGlass)
      .accessibilityLabel(String(localized: "Address"))
      .accessibilityValue(page.spokenAddress)
      .accessibilityHint(String(localized: "Opens search with this page’s address. Touch and hold for link options."))
      .accessibilityAddTraits(page.isLoading ? .updatesFrequently : [])
      .accessibilityActions { addressAccessibilityActions }
      DownloadIndicator(downloads: downloads, size: .bar, accent: Color(rgb: lineColor), visible: fold == 0 && hiddenAnchor != .address, open: actions.openDownloads)
        .presentationSource(.downloads)
      Button(action: actions.pageMenu) {
        Image(systemName: "ellipsis")
          .font(.system(size: BarGlyph.menu, weight: .medium))
          .frame(width: geometry.control, height: geometry.control)
          .contentShape(.rect)
      }
      .buttonStyle(.ardiaGlyphOnGlass)
      .presentationSource(.pageMenu)
      .accessibilityLabel(String(localized: "Page Menu"))
      .accessibilityShowsLargeContentViewer {
        Label(String(localized: "Page Menu"), systemImage: "ellipsis")
      }
    }
    .foregroundStyle(.primary)
  }

  private var addressShape: some View {
    let pillFrame = geometry.pill(width: pillWidth, shift: pillShift)
    let address = geometry.address(forward: showsForward)
    let frame = fold == 1 ? pillFrame : address
    let height = fold == 1 ? BarGeometry.pillHeight : geometry.control
    return ZStack {
      addressCapsule
        .frame(width: address.width, height: geometry.control)
        .opacity(1 - fold)
        .modifier(PullGlyphs())
        .overlay { PullGhost(fold: fold) { _ in PullSearchGhost() } }
        .allowsHitTesting(fold == 0)
        .accessibilityHidden(fold > 0)
      pillContent
        .opacity(fold)
        .modifier(PullGlyphs())
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
    .frame(width: frame.width, height: height)
    .background { loadingLine.modifier(PullGlyphs()) }
    .overlay(alignment: .leading) { sharedLabel.modifier(PullGlyphs()) }
    .background { measuredLabel }
    .clipShape(.capsule)
    .presentationSource(.reader)
    .handedOff(hiddenAnchor == .address)
    .materializedGlass(true, glass, in: .capsule, handedOff: hiddenAnchor == .address, clarity: clarity)
    .searchAnchor(.address, shape: .capsule, glyph: .host(page.barHost), tint: anchorTint)
    .modifier(MorphID(id: .address, namespace: morph))
    .contentShape(.contextMenuPreview, Capsule())
    .contextMenu { addressMenu }
    .frame(height: fold == 1 ? BarGeometry.pillHitHeight : geometry.control)
    .overlay {
      if fold == 1 {
        Button(action: actions.expand) {
          Color.clear.contentShape(.rect)
        }
        .buttonStyle(.ardiaGlyphOnGlass)
        .accessibilityLabel(String(localized: "Show Toolbar"))
        .accessibilityValue(page.spokenAddress)
        .accessibilityHint(String(localized: "Touch and hold for link options."))
      }
    }
    .position(x: frame.midX, y: frame.midY)
  }

  @ViewBuilder
  private var addressMenu: some View {
    if page.shareableURL != nil {
      Button(String(localized: "Copy Link"), systemImage: "link", action: actions.copyLink)
      Button(String(localized: "Share"), systemImage: "square.and.arrow.up", action: actions.share)
    }
    Button(String(localized: "Paste and Go"), systemImage: "doc.on.clipboard", action: actions.pasteAndGo)
    Divider()
    Button(String(localized: "Reload"), systemImage: "arrow.clockwise", action: actions.reload)
    Button(String(localized: "Page Menu"), systemImage: "ellipsis.circle", action: actions.pageMenu)
  }

  @ViewBuilder
  private var addressAccessibilityActions: some View {
    if page.shareableURL != nil {
      Button(String(localized: "Copy Link"), action: actions.copyLink)
    }
    Button(String(localized: "Paste and Go"), action: actions.pasteAndGo)
    Button(String(localized: "Reload"), action: actions.reload)
    Button(String(localized: "Page Menu"), action: actions.pageMenu)
  }

  private var navButton: some View {
    HStack(spacing: 0) {
      navGlyph("chevron.left", label: String(localized: "Back"), enabled: page.canGoBack, action: actions.goBack)
      if showsForward {
        navGlyph("chevron.right", label: String(localized: "Forward"), enabled: true, action: actions.goForward)
          .transition(.opacity)
      }
    }
    .opacity(1 - fold)
    .modifier(PullGlyphs())
  }

  private func navGlyph(_ symbol: String, label: String, enabled: Bool, action: @escaping () -> Void) -> some View {
    Button(action: action) {
      Image(systemName: symbol)
        .font(.system(size: BarGlyph.nav, weight: .medium))
        .foregroundStyle(enabled ? AnyShapeStyle(.primary) : AnyShapeStyle(.tertiary))
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .contentShape(.rect)
    }
    .buttonStyle(.ardiaGlyphOnGlass)
    .disabled(!enabled)
    .accessibilityLabel(label)
    .accessibilityShowsLargeContentViewer {
      Label(label, systemImage: symbol)
    }
  }

  private var loadingLine: some View {
    LoadingLine(page: page, color: lineColor, reduceMotion: reduceMotion)
      .allowsHitTesting(false)
      .accessibilityHidden(true)
  }

  @ViewBuilder
  private func leadingMark(size: CGFloat, lockSize: CGFloat, siteIcon: CGFloat) -> some View {
    if page.shownSecurity.isNotSecure {
      Image(systemName: "lock.open.fill")
        .font(.system(size: lockSize))
        .foregroundStyle(ColorRoles.notSecure.style)
        .frame(width: lockSize + 4, height: size + 2)
        .padding(.trailing, BarLabel.spacing)
        .accessibilityHidden(true)
    } else if !incognito {
      Favicon(image: nil, pageURL: page.url?.absoluteString, size: size)
        .frame(width: size * siteIcon, alignment: .leading)
        .opacity(siteIcon)
        .padding(.trailing, BarLabel.spacing * siteIcon)
    }
  }

  private func addressLabel<Host: View>(siteIcon: CGFloat, @ViewBuilder host: () -> Host) -> some View {
    HStack(spacing: 0) {
      if incognito {
        let eyeSize: CGFloat = fold == 1 ? 15 : 18
        let eyeBox: CGFloat = fold == 1 ? 18 : 22
        IncognitoEyes(size: eyeSize)
          .foregroundStyle(.primary)
          .frame(width: eyeBox, height: eyeBox)
          .padding(.trailing, BarLabel.spacing)
      }
      leadingMark(size: FaviconSize.bar, lockSize: 14.72, siteIcon: siteIcon)
      host()
    }
    .foregroundStyle(.primary)
    .dynamicTypeSize(...DynamicTypeSize.accessibility1)
  }

  private var sharedLabel: some View {
    addressLabel(siteIcon: fold) { HostText(host: page.barHost).fixedFont(.barHost) }
      .frame(width: fold == 1 ? labelWidth : labelSlot, alignment: fold == 1 ? .leading : .center)
      .scaleEffect(fold == 1 ? BarLabel.pillScale : 1, anchor: .leading)
      .padding(.leading, fold == 1 ? BarLabel.pillLeading : geometry.control)
      .allowsHitTesting(false)
      .accessibilityHidden(true)
  }

  private var measuredLabel: some View {
    addressLabel(siteIcon: 1) { Text(page.barHost).fixedFont(.barHost).lineLimit(1) }
      .fixedSize()
      .hidden()
      .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { labelWidth = $0 }
  }

  private var pillContent: some View {
    HStack(spacing: 6) {
      Color.clear.frame(width: labelWidth * BarLabel.pillScale, height: 1)
      DownloadIndicator(downloads: downloads, size: .pill, accent: Color(rgb: lineColor), visible: fold == 1 && hiddenAnchor != .address, open: actions.openDownloads)
    }
    .padding(.horizontal, BarLabel.pillLeading)
    .frame(height: BarGeometry.pillHeight)
    .fixedSize()
    .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { pillWidth = $0 }
    .foregroundStyle(.primary)
  }
}

private struct PullGlassContainer<Content: View>: View {
  let gap: CGFloat
  @ViewBuilder let content: Content
  @Environment(\.deckTransition) private var deckTransition

  var body: some View {
    let ghosts = deckTransition?.bar?.ghosts ?? 0
    GlassEffectContainer(spacing: GlassTokens.barMergeSpacing + (min(gap, GlassTokens.barMergeSpacing) - GlassTokens.barMergeSpacing) * ghosts) {
      content
    }
  }
}

private struct PullGlyphs: ViewModifier {
  @Environment(\.deckTransition) private var deckTransition

  func body(content: Content) -> some View {
    content.compositingGroup().opacity(Double(deckTransition?.bar?.glyphs ?? 1))
  }
}

private struct PullGhost<Ghost: View>: View {
  let fold: CGFloat
  @ViewBuilder let ghost: (DeckPullBarState) -> Ghost
  @Environment(\.deckTransition) private var deckTransition

  var body: some View {
    if let bar = deckTransition?.bar, bar.ghosts > 0 {
      ghost(bar)
        .foregroundStyle(.primary)
        .opacity(bar.ghosts * (1 - fold))
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
  }
}

private struct PullLeadingGhost: View {
  let spaces: Bool

  var body: some View {
    if spaces {
      Image(systemName: "laptopcomputer").font(.system(size: BarGlyph.deckGhost, weight: .medium))
    } else {
      IncognitoEyes(isOpen: true, size: 20)
    }
  }
}

private struct PullSearchGhost: View {
  var body: some View {
    HStack(spacing: Spacing.tight) {
      Image(systemName: "magnifyingglass")
        .font(.system(size: BarGlyph.deckSearch, weight: .medium))
        .foregroundStyle(.primary)
      Text(String(localized: "Search Tabs"))
        .font(.callout)
        .foregroundStyle(Color(uiColor: .placeholderText))
    }
    .padding(.horizontal, Spacing.page)
    .frame(maxWidth: .infinity, alignment: .leading)
  }
}

private enum BarLabel {
  static let pillLeading: CGFloat = Spacing.small
  static let pillScale = FixedFont.pillHost.size / FixedFont.barHost.size
  static let spacing: CGFloat = 6
}

private enum BarGlyph {
  static let pointPerSide: CGFloat = 0.78
  static let nav: CGFloat = 19 * pointPerSide
  static let search: CGFloat = 17 * pointPerSide
  static let menu: CGFloat = 23.3 * pointPerSide
  static let deckGhost: CGFloat = 18
  static let deckSearch: CGFloat = 14
}

private struct MorphID: ViewModifier {
  let id: SearchAnchorID
  let namespace: Namespace.ID?

  func body(content: Content) -> some View {
    if let namespace {
      content.glassEffectID(id.rawValue, in: namespace)
    } else {
      content
    }
  }
}

extension Color {
  init(rgb: RGB) {
    self = RGBA(rgb).color
  }
}

struct HostText: View {
  let host: String

  var body: some View {
    let candidates = PageHost.fittingCandidates(host)
    ViewThatFits(in: .horizontal) {
      ForEach(candidates, id: \.self) { candidate in
        Text(candidate).lineLimit(1).fixedSize()
      }
      Text(candidates.last ?? host).lineLimit(1).truncationMode(.head)
    }
    .accessibilityLabel(host)
  }
}
#endif
