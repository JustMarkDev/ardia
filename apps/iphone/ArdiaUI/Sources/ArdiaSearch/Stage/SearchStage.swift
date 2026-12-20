import ArdiaDesign
import ArdiaShell
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

enum MorphPhase: Equatable {
  case anchored
  case open
  case closing
}

struct SearchStage: View {
  @Environment(\.searchGlassClarity) private var searchClarity
  @Environment(\.glassClarity) private var clarity
  let model: AppModel
  let session: SearchSession
  let rider: KeyboardRider
  let commandBar: Bool
  @Environment(\.screenSpace) private var screenSpace

  @State private var query: SearchQuery
  @State private var phase = MorphPhase.anchored
  @State private var morph: CGFloat = 0
  @State private var contentShown = false
  @State private var companionShown = false
  @State private var glyphShown = true
  @State private var tintShown = true
  @State private var backdropShown = false
  @State private var wantsFocus = true
  @State private var drag: CGFloat = 0
  @State private var dragOrigin: CGFloat = 0
  @State private var listScroll = SearchListScroll.rest
  @State private var pinned = false
  @State private var fieldBacking = true
  @State private var departing = false
  @State private var selectAllToken = 0
  @State private var pendingDelete: String?

  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
  @Environment(\.colorSchemeContrast) private var contrast
  @Environment(\.dynamicTypeSize) private var dynamicTypeSize
  @Environment(\.colorScheme) private var scheme

  init(model: AppModel, session: SearchSession, rider: KeyboardRider, commandBar: Bool = false) {
    self.model = model
    self.session = session
    self.rider = rider
    self.commandBar = commandBar
    let page = session.anchor == .address ? model.selectedTab.flatMap { tab in
      tab.hasPage ? SearchContext.CurrentPage(url: tab.url, title: tab.title, tabID: tab.id) : nil
    } : nil
    _query = State(initialValue: SearchQuery(
      core: model.core,
      makeSettingsSearch: model.makeSettingsSearch,
      context: SearchContext(currentPage: page, browseForMeAvailable: true),
      incognito: session.incognito || model.isIncognito
    ))
  }

  private var fontScale: CGFloat { Typography.fontScale(for: dynamicTypeSize) }
  private var fieldHeight: CGFloat { SearchGeometry.fieldHeight(fontScale: fontScale) }
  private var incognito: Bool { query.incognito }
  private var fieldScheme: ColorScheme { incognito ? .dark : scheme }
  private var usesSearchTint: Bool { !commandBar && !reduceTransparency && contrast == .standard }
  private var accent: Color {
    RGBA(SpaceInk.accent(for: model.spaceLook, dark: fieldScheme == .dark).ink).color
  }

  var body: some View {
    GeometryReader { proxy in
      let bar = commandBarPlacement(container: proxy)
      let safeTop = max(screenSpace.safeInsets.top - proxy.frame(in: .global).minY, 0)
      let field = bar.map { CGRect(x: $0.left, y: $0.top, width: $0.width, height: fieldHeight) }
        ?? SearchGeometry.fieldFrame(container: proxy.size, height: fieldHeight, safeTop: safeTop)
      let lead = SearchGeometry.leadFrame(anchor: anchorFrame, field: field)
      ZStack(alignment: .bottom) {
        backdrop
        ZStack(alignment: .topLeading) {
          if let bar {
            commandPanel(bar, field: field, height: proxy.size.height)
          } else if hasPhonePanel {
            phonePanel(container: proxy.size, field: field, safeTop: safeTop)
              .offset(y: reduceMotion ? 0 : (lead.minY - field.minY) * (1 - morph))
              .simultaneousGesture(dismissDrag(height: proxy.size.height, overList: true))
          }
          fieldBar(height: proxy.size.height)
            .modifier(MorphFrame(from: lead, to: field, progress: morph))
        }
        .frame(width: proxy.size.width, height: proxy.size.height, alignment: .topLeading)
        .offset(y: departing && !reduceMotion ? -SearchGeometry.departLift : SearchDismiss.offset(for: drag))
        .opacity(departing ? 0 : 1)
        .allowsHitTesting(!departing && phase != .closing)
        .incognitoGlassScheme(incognito)
      }
    }
    .ignoresSafeArea(.container, edges: commandBar ? DuoMetrics.commandBarIgnoredEdges(in: screenSpace) : .top)
    .ignoresSafeArea(.keyboard)
    .accessibilityAddTraits(.isModal)
    .accessibilityAction(.escape) { close(fromDrag: false) }
    .confirmationDialog(
      "Delete This Search?",
      isPresented: Binding(get: { pendingDelete != nil }, set: { if !$0 { pendingDelete = nil } }),
      titleVisibility: .visible,
      presenting: pendingDelete
    ) { text in
      Button("Delete", role: .destructive) {
        model.haptics.play(.warning)
        Task { await query.forget(text) }
      }
    } message: { text in
      Text("“\(text)” will be removed from your history on this iPhone.")
    }
    .onAppear(perform: open)
    .onChange(of: session.query) { _, text in
      query.update(text)
      if query.context.currentPage != nil { selectAllToken += 1 }
    }
    .onChange(of: query.scope) { was, now in
      if was == nil, now != nil { model.haptics.play(.selection) }
    }
    .task { await query.start() }
  }

  private func commandBarPlacement(container proxy: GeometryProxy) -> DuoMetrics.CommandBarPlacement? {
    guard commandBar else { return nil }
    return DuoMetrics.commandBarPlacement(
      availableWidth: proxy.size.width,
      safeTop: screenSpace.safeInsets.top,
      keyboardTop: proxy.size.height,
      stageTop: proxy.frame(in: .global).minY
    )
  }

  private var hasPhonePanel: Bool {
    !commandBar && (!query.rows.isEmpty || query.showsIncognitoCaption || (query.showsPins && phase != .anchored))
  }

  private var panelGlass: Glass {
    guard usesSearchTint else { return clarity.glass }
    return clarity.glass.tint(GlassTokens.searchPanelCloud.resolved(for: fieldScheme).color)
  }

  private func companion(height: CGFloat, maxHeight: CGFloat? = nil, opensDownward: Bool) -> some View {
    SearchCompanion(
      query: query,
      allowsPins: phase != .anchored,
      menusLive: phase == .open && companionShown,
      fontScale: fontScale,
      maxHeight: maxHeight,
      opensDownward: opensDownward,
      rowActions: rowActions,
      pinActions: SearchPinActions(open: openPin, copyLink: copy, share: share),
      close: { close(fromDrag: false) },
      scrolled: { listScroll = $0 }
    )
    .opacity(companionShown ? companionOpacity(height: height) : 0)
  }

  private func phonePanel(container: CGSize, field: CGRect, safeTop: CGFloat) -> some View {
    let available = max(container.height - safeTop - SearchGeometry.phoneTopMargin, 0)
    let panelHeight = min(available, SearchGeometry.phoneMaxPanelHeight)
    let width = max(container.width - 2 * SearchGeometry.panelInset, 0)
    let bottom = max(field.minY - SearchGeometry.fieldGap, 0)
    let radius = field.height / 2 + SearchGeometry.fieldGap
    let panel = UnevenRoundedRectangle(topLeadingRadius: radius, topTrailingRadius: radius, style: .continuous)
    let listMaxHeight = max(panelHeight - (container.height - bottom), 0)
    return companion(height: container.height, maxHeight: listMaxHeight, opensDownward: false)
      .frame(width: width)
      .padding(.bottom, container.height - bottom + BackdropTiming.overhang)
      .clipShape(panel)
      .materializedGlass(companionShown, panelGlass, in: panel, clarity: clarity)
      .padding(.bottom, -BackdropTiming.overhang)
      .opacity(companionShown ? companionOpacity(height: container.height) : 0)
      .scaleEffect(phase == .closing && !reduceMotion ? 0.97 : 1, anchor: .bottom)
      .frame(height: panelHeight, alignment: .bottom)
      .frame(width: container.width, height: container.height, alignment: .bottom)
  }

  private func commandPanel(_ bar: DuoMetrics.CommandBarPlacement, field: CGRect, height: CGFloat) -> some View {
    let rise = DuoMetrics.commandBarRise(companionShown ? 1 : 0, reduceMotion: reduceMotion)
    let panel = RoundedRectangle(cornerRadius: Radius.panel, style: .continuous)
    let below = max(bar.maxHeight - field.height - SearchGeometry.fieldGap, 0)
    return companion(height: height, opensDownward: true)
      .frame(width: bar.width, height: below)
      .padding(.top, field.height + SearchGeometry.fieldGap)
      .background {
        panel.fill(Material.searchBackdrop(clarity: searchClarity))
      }
      .clipShape(panel)
      .scaleEffect(rise.scale, anchor: .top)
      .opacity(rise.opacity)
      .frame(width: bar.width, height: bar.maxHeight, alignment: .top)
      .position(x: bar.left + bar.width / 2, y: bar.top + bar.maxHeight / 2)
  }

  private var backdrop: some View {
    ZStack {
      SearchBackdrop(shown: backdropShown, incognito: incognito, reduceMotion: reduceMotion, dimmed: usesSearchTint)
        .opacity(backdropOpacity)
      Button { close(fromDrag: false) } label: {
        Color.clear.contentShape(.rect)
      }
      .buttonStyle(.ardiaGlyphOnGlass)
      .accessibilityLabel("Close Search")
      .accessibilitySortPriority(-1)
    }
    .ignoresSafeArea()
  }

  private var backdropOpacity: Double {
    guard drag > 0 else { return 1 }
    return max(1 - drag / 400, 0)
  }

  private func companionOpacity(height: CGFloat) -> Double {
    guard drag > 0 else { return 1 }
    return max(1 - drag / (height + SearchDismiss.upwardLimit), 0)
  }

  private var anchorFrame: CGRect? {
    session.anchor.flatMap { model.searchAnchors[$0]?.frame }
  }

  private var anchorTint: RGBA? {
    session.anchor.flatMap { model.searchAnchors[$0]?.tint }
  }

  private var fieldGlass: Glass {
    if morph == 0, let anchorTint, !incognito {
      return clarity.glass.tint(anchorTint.color.opacity(tintShown ? 1 : 0))
    }
    if usesSearchTint {
      return clarity.glass.tint(GlassTokens.searchFieldTint.resolved(for: fieldScheme).color)
    }
    return GlassTokens.glass(clarity: clarity, interactive: false, tint: nil, incognito: incognito)
  }

  private var anchorGlyph: SearchAnchorGlyph? {
    session.anchor.flatMap { model.searchAnchors[$0]?.glyph }
  }

  @ViewBuilder
  private var leadGlyph: some View {
    switch anchorGlyph {
    case .symbol(let name):
      Image(systemName: name)
        .fixedFont(.init(size: 18, weight: .medium, cap: DynamicTypeCap.chrome))
        .foregroundStyle(SemanticColor.text.scheme.style)
    case .host(let host):
      Text(host).fixedFont(.barHost).foregroundStyle(SemanticColor.text.scheme.style).lineLimit(1)
        .padding(.horizontal, SearchGeometry.hostLeading)
    case .some(.none), nil:
      EmptyView()
    }
  }

  private var glyphAlignment: Alignment {
    if case .host = anchorGlyph { return .leading }
    return .center
  }

  private func fieldBar(height: CGFloat) -> some View {
    let insidePanel = hasPhonePanel && companionShown
    return SearchFieldContent(
      query: query,
      wantsFocus: wantsFocus,
      selectAllToken: selectAllToken,
      fontScale: fontScale,
      accent: accent,
      controls: fieldControls
    )
    .padding(.leading, SearchGeometry.fieldLeading)
    .padding(.trailing, SearchGeometry.fieldTrailing)
    .frame(maxWidth: .infinity, maxHeight: .infinity)
    .opacity(contentShown ? 1 : 0)
    .overlay(alignment: glyphAlignment) {
      leadGlyph
        .opacity(glyphShown && !reduceMotion ? 1 : 0)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
    .clipShape(.capsule)
    .contentShape(.capsule)
    .materializedGlass(!insidePanel, fieldGlass, in: .capsule, clarity: clarity)
    .background {
      Capsule()
        .fill(.fill.secondary)
        .opacity(insidePanel ? 1 : 0)
    }
    .background {
      Capsule()
        .fill(Material.searchBackdrop(clarity: searchClarity))
        .opacity(fieldBacking && !backdropShown ? 1 : 0)
        .animation(BackdropTiming.curve(reduceMotion: reduceMotion).animation, value: backdropShown)
    }
    .simultaneousGesture(dismissDrag(height: height))
  }

  private var fieldControls: SearchFieldControls {
    SearchFieldControls(
      field: SearchFieldActions(
        change: { text, edit in query.update(text, isDeletion: edit == .deleted, isPaste: edit == .pasted) },
        submit: { apply(query.commitTyped()) },
        escape: { close(fromDrag: false) },
        arrow: { up in query.moveHighlight(up: up, rowsBelowField: commandBar) },
        accept: { query.acceptCompletion() },
        dismissCompletion: { query.dismissCompletion() },
        acceptScope: {
          guard query.acceptOfferedScope() else { return false }
          wantsFocus = true
          return true
        },
        leaveScope: {
          guard query.leaveScope() else { return false }
          wantsFocus = true
          return true
        }
      ),
      clear: {
        query.update("", isDeletion: true)
        wantsFocus = true
      },
      voice: {
        model.isIncognito = incognito
        model.present(.voiceSearch, from: .voice)
      },
      toggleIncognito: {
        let next = !incognito
        query.setIncognito(next)
        model.isIncognito = next
      }
    )
  }

  private var rowActions: SearchRowActions {
    SearchRowActions(
      open: { row in apply(query.commit(row)) },
      fill: { row in apply(query.commit(row)) },
      copyLink: copyLink,
      copyValue: { value in
        copy(value)
      },
      share: share,
      openOtherSide: { row in
        switch query.commit(row) {
        case .open(let url, let side): apply(.open(url, incognito: !side))
        case .switchTab: if let url = row.pageURL, let validated = try? model.core.validateExternalUrl(url, source: .typed) { apply(.open(validated, incognito: !incognito)) }
        case .fillField: if let url = row.pageURL, let validated = try? model.core.validateExternalUrl(url, source: .typed) { apply(.open(validated, incognito: !incognito)) }
        case let other: apply(other)
        }
      },
      delete: { text in pendingDelete = text }
    )
  }

  private func dismissDrag(height containerHeight: CGFloat, overList: Bool = false) -> some Gesture {
    DragGesture(minimumDistance: SearchDismiss.activation, coordinateSpace: .global)
      .onChanged { value in
        guard abs(value.translation.width) < SearchDismiss.horizontalFailure || abs(value.translation.height) > abs(value.translation.width) else { return }
        let pull = value.translation.height
        if overList, listScroll.scrolls, !pinned {
          if listScroll.hiddenAbove { dragOrigin = pull }
          guard !listScroll.hiddenAbove, pull > dragOrigin else { return }
        }
        if !pinned {
          pinned = true
          rider.pin()
        }
        drag = pull - dragOrigin
        if drag > SearchDismiss.keyboardRelease, wantsFocus { wantsFocus = false }
      }
      .onEnded { value in
        let height = value.translation.height - dragOrigin
        dragOrigin = 0
        guard pinned || !overList || !listScroll.scrolls else { return }
        if SearchDismiss.shouldDismiss(translation: height, velocity: value.velocity.height, height: containerHeight) {
          close(fromDrag: true, velocity: value.velocity.height)
        } else {
          let animation = Motion.snap.animation(reduceMotion: reduceMotion)
          withAnimation(animation) { drag = 0 }
          unpin(animation: animation)
          wantsFocus = true
        }
      }
  }

  private func open() {
    if !session.query.isEmpty {
      query.update(session.query)
      if query.context.currentPage != nil { selectAllToken += 1 }
    }
    wantsFocus = true
    backdropShown = true
    if reduceMotion {
      phase = .open
      morph = 1
      glyphShown = false
      tintShown = false
      withAnimation(Motion.fade) {
        contentShown = true
        companionShown = true
      }
      return
    }
    withAnimation(Motion.snap.animation) {
      phase = .open
      morph = 1
      tintShown = false
    }
    withAnimation(SearchMorph.fadeOut) { glyphShown = false }
    withAnimation(SearchMorph.fadeIn) { contentShown = true }
    withAnimation(Motion.fade.delay(SearchMorph.companionDelay)) { companionShown = true }
  }

  private func close(fromDrag: Bool, velocity: CGFloat = 0) {
    guard phase != .closing, !departing, model.shell.search == session else { return }
    query.cancel()
    wantsFocus = false
    backdropShown = false
    fieldBacking = false
    let epoch = model.beginSearchClose()
    if fromDrag { model.haptics.play(.commit) }
    if reduceMotion {
      unpin(animation: Motion.fade)
      withAnimation(Motion.fade) {
        phase = .closing
        contentShown = false
        companionShown = false
        drag = 0
      } completion: {
        handBack(epoch)
      }
      return
    }
    withAnimation(SearchMorph.fadeOut) {
      contentShown = false
      companionShown = false
    }
    withAnimation(SearchMorph.fadeIn) { glyphShown = true }
    let fold = fromDrag
      ? Motion.layout.animation(velocity: velocity, over: max(SearchDismiss.foldDistance - drag, 1))
      : Motion.layout.animation
    unpin(animation: fold)
    withAnimation(fold) {
      phase = .closing
      morph = 0
      tintShown = true
      drag = 0
    } completion: {
      handBack(epoch)
    }
  }

  private func unpin(animation: Animation) {
    guard pinned else { return }
    pinned = false
    rider.release(animation: animation)
  }

  private func handBack(_ epoch: Int) {
    var transaction = Transaction()
    transaction.disablesAnimations = true
    withTransaction(transaction) { model.finishSearchClose(epoch) }
  }

  private func apply(_ outcome: SearchOutcome) {
    switch outcome {
    case .open(let url, let incognito):
      depart {
        if session.anchor == .address {
          model.loadInSelectedTab(url, isPrivate: incognito)
        } else {
          model.openPage(url, isPrivate: incognito)
        }
      }
    case .switchTab(let id):
      depart { model.selectTab(id: id) }
    case .copy(let value):
      copy(value)
      model.toasts.show(Toast(key: "copied", title: String(localized: "Copied \(value)"), systemImage: "equal.circle", outcome: .success))
    case .settings(let page):
      depart {
        model.send(.closeSearch)
        model.send(.present(.settings(page: page)))
      }
    case .browseForMe(let text):
      let isPrivate = incognito
      depart {
        model.send(.closeSearch)
        guard BrowseForMeRequests.shared.browse(text, isPrivate: isPrivate) else { return }
        model.send(.presentCover(.browseForMe))
      }
    case .fillField(let url):
      query.update(url)
      wantsFocus = true
    case .refused:
      model.haptics.play(.error)
      model.toasts.show(Toast(key: "refused", title: "Ardia Can’t Open This Address", systemImage: "exclamationmark.triangle", outcome: .error))
    case .nothing:
      break
    }
  }

  private func depart(then action: () -> Void) {
    guard phase != .closing, !departing, model.shell.search == session else { return }
    action()
    guard model.shell.search == nil else { return }
    query.cancel()
    wantsFocus = false
    backdropShown = false
    withAnimation(reduceMotion ? Motion.fade : Motion.depart.animation) {
      departing = true
    }
  }

  private func openPin(_ link: PinnedLink) {
    if model.pinnedTab(for: link) == nil {
      guard let validated = try? model.core.validateExternalUrl(link.url, source: .sync), validated.kind == .web else { return apply(.refused) }
    }
    depart { _ = model.openPinned(link) }
  }

  private func copyLink(_ value: String) {
    #if canImport(UIKit)
    guard incognito else { return copy(value) }
    guard value.utf8.count <= SearchInput.longestPaste, let url = URL(string: value) else { return }
    LinkPasteboard.copy(url, isPrivate: true)
    #endif
  }

  private func copy(_ value: String) {
    #if canImport(UIKit)
    UIPasteboard.general.string = SearchInput.clamp(value, toUTF8: SearchInput.longestPaste)
    #endif
  }

  private func share(_ url: String) {
    model.send(.present(.share(url: url)))
  }
}
