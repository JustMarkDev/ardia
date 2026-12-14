import ArdiaDesign
import ArdiaShell
import SwiftUI

struct SearchPinActions {
  var open: (PinnedLink) -> Void
  var copyLink: (String) -> Void
  var share: (String) -> Void
}

struct SearchCompanion: View {
  let query: SearchQuery
  let allowsPins: Bool
  let menusLive: Bool
  let width: CGFloat
  let fontScale: CGFloat
  var opensDownward = false
  let rowActions: SearchRowActions
  let pinActions: SearchPinActions
  let close: () -> Void

  var body: some View {
    ZStack(alignment: .bottom) {
      if query.showsIncognitoCaption {
        Text("You’re browsing Incognito")
          .font(.system(size: 16, weight: .medium))
          .foregroundStyle(IncognitoColors.caption.color)
          .frame(maxWidth: .infinity, maxHeight: .infinity)
          .transition(.opacity)
      }
      ScrollView {
        VStack(spacing: 0) {
          if query.showsPins, allowsPins {
            SearchPinsRow(
              pins: query.idle.pins,
              width: width,
              showsTitles: fontScale < LargeTextThreshold.hidesPinTitles,
              menusLive: menusLive,
              open: pinActions.open,
              copyLink: pinActions.copyLink,
              share: pinActions.share
            )
            .transition(.opacity)
          }
          rows
        }
      }
      .defaultScrollAnchor(opensDownward ? .top : .bottom, for: .alignment)
      .defaultScrollAnchor(opensDownward ? .top : .bottom, for: .initialOffset)
      .defaultScrollAnchor(opensDownward ? .top : .bottom, for: .sizeChanges)
      .scrollBounceBehavior(.basedOnSize)
      .scrollDismissesKeyboard(.never)
      .scrollIndicators(.hidden)
      .transaction(value: allowsPins) { $0.animation = nil }
      .onTapGesture(perform: close)
    }
    .padding(.top, SearchGeometry.companionTop)
    .animation(Motion.fade, value: query.showsPins)
  }

  private var rows: some View {
    let typed = query.text
    let highlighted = query.highlighted
    let incognito = query.incognito
    let wraps = fontScale > LargeTextThreshold.wrapsSearchRows
    let enumerated = Array(query.rows.enumerated())
    let ordered = opensDownward ? enumerated : enumerated.reversed()
    return VStack(spacing: 0) {
      ForEach(Array(ordered), id: \.element.id) { index, row in
        SearchRowView(
          row: row,
          typedPrefix: row.typedPrefixLength(for: typed),
          incognito: incognito,
          highlighted: highlighted == index,
          wraps: wraps,
          actions: rowActions
        )
        .equatable()
        .accessibilitySortPriority(1)
      }
    }
    .padding(.horizontal, SearchGeometry.rowsSide)
  }
}

struct SearchFieldControls {
  var field: SearchFieldActions
  var clear: () -> Void
  var voice: () -> Void
  var toggleIncognito: () -> Void
}

struct SearchFieldContent: View {
  let query: SearchQuery
  let wantsFocus: Bool
  let selectAllToken: Int
  let fontScale: CGFloat
  let accent: Color
  let controls: SearchFieldControls

  @Environment(\.colorScheme) private var scheme

  var body: some View {
    HStack(spacing: SearchGeometry.accessorySpacing) {
      if let scope = query.scope {
        SearchScopePill(scope: scope, incognito: query.incognito, accent: accent) { _ = controls.field.leaveScope() }
      }
      SearchTextField(
        text: query.text,
        completion: query.completion,
        wantsFocus: wantsFocus,
        selectsAllOnFocus: query.context.currentPage != nil,
        selectAllToken: selectAllToken,
        fontSize: FixedFont.searchField.scaledSize(fontScale: fontScale),
        incognito: query.incognito,
        accent: accent,
        placeholder: query.placeholder,
        offersScope: query.offeredScope != nil,
        actions: controls.field
      )
      .frame(maxWidth: .infinity)
      .accessibilitySortPriority(2)
      accessories
    }
    .animation(Motion.fade, value: query.scope)
  }

  private var accessoryInk: Color {
    SearchInk.color(SearchInk.tertiary, scheme: scheme, incognito: query.incognito)
  }

  private var showsVoice: Bool {
    !query.incognito && fontScale <= LargeTextThreshold.hidesVoiceButton && VoiceAvailability.isAvailable
  }

  private var accessories: some View {
    HStack(spacing: 0) {
      if let offered = query.offeredScope, query.scope == nil {
        SearchScopeOffer(scope: offered, incognito: query.incognito) { _ = controls.field.acceptScope() }
      }
      Group {
        if !query.text.isEmpty {
          Button("Clear Text", systemImage: "xmark.circle.fill", action: controls.clear)
            .font(.system(size: SearchGeometry.accessoryGlyph))
            .foregroundStyle(accessoryInk)
            .frame(width: HitTarget.minimum, height: HitTarget.minimum)
            .padding(.trailing, SearchGeometry.clearGap)
        } else if showsVoice {
          Button("Voice Search", systemImage: "mic", action: controls.voice)
            .font(.system(size: SearchGeometry.accessoryGlyph))
            .foregroundStyle(accessoryInk)
            .presentationSource(.voice)
            .padding(.leading, SearchGeometry.voiceLead)
            .frame(width: HitTarget.minimum, height: HitTarget.minimum)
            .transition(.opacity.combined(with: .offset(x: -8)).animation(Motion.fade))
        }
      }
      .labelStyle(.iconOnly)
      .buttonStyle(.ardiaGlyphOnGlass)
      IncognitoToggle(isOn: query.incognito, showsWord: fontScale <= LargeTextThreshold.hidesVoiceButton, toggle: controls.toggleIncognito)
    }
    .animation(Motion.fade, value: query.text.isEmpty)
    .animation(Motion.fade, value: query.offeredScope)
  }
}
