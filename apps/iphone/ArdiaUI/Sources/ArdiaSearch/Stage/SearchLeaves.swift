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
  let rowsBelowField: Bool
  let rowActions: SearchRowActions
  let pinActions: SearchPinActions
  let close: () -> Void
  @State private var position = ScrollPosition(idType: String.self)

  private var highlightedID: String? {
    guard let index = query.highlighted, query.rows.indices.contains(index) else { return nil }
    return query.rows[index].id
  }

  private var fieldEdge: Edge { rowsBelowField ? .top : .bottom }

  var body: some View {
    Group {
      if rowsBelowField {
        ZStack {
          if query.showsIncognitoCaption {
            incognitoCaption.frame(maxHeight: .infinity)
          }
          scrollingSuggestions
        }
        .padding(.top, Spacing.tight)
      } else {
        ViewThatFits(in: .vertical) {
          suggestions
            .padding(.top, SearchGeometry.phoneResultsTop)
            .fixedSize(horizontal: false, vertical: true)
          GeometryReader { viewport in
            let edge = min(SearchGeometry.phoneResultsTop, max(viewport.size.height - RowMetrics.minHeight, 0))
            scrollingSuggestions
              .contentMargins(.top, edge, for: .scrollContent)
              .modifier(SearchResultsEdge(height: edge))
          }
        }
      }
    }
    .onChange(of: highlightedID) { _, id in
      if let id {
        position.scrollTo(id: id)
      } else {
        position.scrollTo(edge: fieldEdge)
      }
    }
    .onChange(of: query.text) { position.scrollTo(edge: fieldEdge) }
    .animation(Motion.fade, value: query.showsPins)
  }

  private var incognitoCaption: some View {
    Text("You’re browsing Incognito")
      .font(.callout.weight(.medium))
      .multilineTextAlignment(.center)
      .foregroundStyle(SemanticColor.supporting.color)
      .padding(.horizontal, Spacing.page)
      .frame(maxWidth: .infinity)
      .transition(.opacity)
  }

  private var suggestions: some View {
    VStack(spacing: 0) {
      if !rowsBelowField, query.showsIncognitoCaption {
        incognitoCaption.frame(minHeight: RowMetrics.minHeight)
      }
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

  private var scrollingSuggestions: some View {
    ScrollView {
      suggestions
    }
    .defaultScrollAnchor(rowsBelowField ? .top : .bottom)
    .scrollPosition($position)
    .scrollBounceBehavior(.basedOnSize)
    .scrollDismissesKeyboard(.never)
    .scrollIndicators(.hidden)
    .transaction(value: allowsPins) { $0.animation = nil }
    .onTapGesture(perform: close)
  }

  private var rows: some View {
    let typed = query.text
    let highlighted = query.highlighted
    let incognito = query.incognito
    let wraps = fontScale > LargeTextThreshold.wrapsSearchRows
    var ordered = Array(query.rows.enumerated())
    if !rowsBelowField { ordered.reverse() }
    return VStack(spacing: 0) {
      ForEach(ordered, id: \.element.id) { index, row in
        SearchRowView(
          row: row,
          typedPrefix: row.typedPrefixLength(for: typed),
          incognito: incognito,
          highlighted: highlighted == index,
          wraps: wraps,
          actions: rowActions
        )
        .equatable()
        .accessibilitySortPriority(1 / Double(index + 1))
      }
    }
    .scrollTargetLayout()
    .padding(.horizontal, rowsBelowField ? Spacing.page : SearchGeometry.fieldGap)
  }
}

private struct SearchResultsEdge: ViewModifier {
  let height: CGFloat
  @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
  @Environment(\.colorSchemeContrast) private var contrast

  func body(content: Content) -> some View {
    if reduceTransparency || contrast == .increased || height == 0 {
      content
    } else {
      content
        .mask {
          VStack(spacing: 0) {
            LinearGradient(colors: [.clear, .black], startPoint: .top, endPoint: .bottom)
              .frame(height: height)
            Color.black
          }
        }
        .overlay(alignment: .top) {
          Rectangle()
            .fill(.ultraThinMaterial)
            .frame(height: height)
            .mask {
              LinearGradient(
                stops: [
                  .init(color: .clear, location: 0),
                  .init(color: .black, location: 0.25),
                  .init(color: .clear, location: 1),
                ],
                startPoint: .top,
                endPoint: .bottom
              )
            }
            .allowsHitTesting(false)
            .accessibilityHidden(true)
        }
    }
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
  let commandBar: Bool
  let wantsFocus: Bool
  let selectAllToken: Int
  let fontScale: CGFloat
  let accent: Color
  let controls: SearchFieldControls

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
          Button(action: controls.clear) {
            Label("Clear Text", systemImage: "xmark.circle.fill")
              .font(.system(size: SearchGeometry.accessoryGlyph))
              .frame(width: HitTarget.minimum, height: HitTarget.minimum)
              .contentShape(.rect)
          }
          .padding(.trailing, commandBar ? SearchGeometry.accessorySpacing : 0)
        } else if showsVoice {
          Button("Voice Search", systemImage: "mic", action: controls.voice)
            .font(.system(size: SearchGeometry.accessoryGlyph))
            .presentationSource(.voice)
            .padding(.leading, SearchGeometry.voiceLead)
            .frame(width: HitTarget.minimum, height: HitTarget.minimum)
            .transition(.opacity.combined(with: .offset(x: -8)).animation(Motion.fade))
        }
      }
      .labelStyle(.iconOnly)
      .foregroundStyle(SemanticColor.supporting.color)
      .buttonStyle(.ardiaGlyphOnGlass)
      IncognitoToggle(isOn: query.incognito, showsWord: fontScale <= LargeTextThreshold.hidesVoiceButton, toggle: controls.toggleIncognito)
    }
    .animation(Motion.fade, value: query.text.isEmpty)
    .animation(Motion.fade, value: query.offeredScope)
  }
}
