import ArdiaDesign
import ArdiaShell
import SwiftUI

struct StartBarActions {
  var leading: () -> Void
  var plus: () -> Void
  var menu: (StartPlusMenuItem) -> Void
  var settings: () -> Void
  var selectSpace: (String) -> Void = { _ in }
}

struct StartBar: View {
  let leading: StartLeading
  let plusWidth: CGFloat
  let gap: CGFloat
  let incognito: Bool
  let canReopen: Bool
  let searching: Bool
  let hidesPlusGlass: Bool
  var spaces: [SpaceEntry] = []
  var currentSpaceID: String?
  let actions: StartBarActions

  @Environment(\.searchMorphNamespace) private var morph
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.glassClarity) private var clarity

  private var glyphFade: Animation {
    reduceMotion ? Motion.fade : Motion.contentHide.animation
  }

  var body: some View {
    GlassEffectContainer(spacing: GlassTokens.barMergeSpacing) {
      HStack(spacing: gap) {
        Button(leading.title, systemImage: leading.symbol, action: actions.leading)
          .fixedFont(.init(size: 16, weight: .medium))
          .dynamicTypeSize(.large)
          .frame(width: BarInsets.control, height: BarInsets.control)
          .contentShape(.circle)
          .presentationSource(.spaces)
          .accessibilityShowsLargeContentViewer()
          .materializedGlass(!searching, clarity.glass.interactive(), in: .circle, clarity: clarity)
          .contextMenu {
            if spaces.count > 1 {
              ForEach(spaces) { space in
                let selected = space.id == currentSpaceID
                Button {
                  actions.selectSpace(space.id)
                } label: {
                  Label(space.name, systemImage: selected ? "checkmark" : (space.symbol ?? "square.stack"))
                }
              }
            }
          }
          .roundMenuPreview()
        plus
        Button("Settings", systemImage: "gearshape", action: actions.settings)
          .fixedFont(.init(size: 16, weight: .medium))
          .dynamicTypeSize(.large)
          .frame(width: BarInsets.control, height: BarInsets.control)
          .contentShape(.circle)
          .presentationSource(.settings)
          .accessibilityShowsLargeContentViewer()
          .materializedGlass(!searching, clarity.glass.interactive(), in: .circle, clarity: clarity)
      }
      .labelStyle(.iconOnly)
      .buttonStyle(.ardiaGlyphOnGlass)
      .foregroundStyle(.primary.opacity(searching ? 0 : 1))
      .animation(glyphFade, value: searching)
    }
    .incognitoGlassScheme(incognito)
    .allowsHitTesting(!searching)
    .accessibilityHidden(searching)
  }

  private var plus: some View {
    Button(action: actions.plus) {
      Image(systemName: "plus")
        .fixedFont(.init(size: 18, weight: .medium))
        .dynamicTypeSize(.large)
        .handedOff(hidesPlusGlass)
        .frame(width: plusWidth, height: BarInsets.control)
        .contentShape(.capsule)
    }
    .keyboardShortcut("t", modifiers: .command)
    .accessibilityShowsLargeContentViewer {
      Label(incognito ? "New Incognito Tab" : "New Tab", systemImage: "plus")
    }
    .materializedGlass(!searching, clarity.glass.interactive(), in: .capsule, handedOff: hidesPlusGlass, clarity: clarity)
    .modifier(SharedMorphID(id: SearchAnchorID.startPlus.rawValue, namespace: morph))
    .searchAnchor(.startPlus, shape: .capsule, glyph: .symbol("plus"))
    .contextMenu {
      ForEach(StartPlusMenuItem.items(incognito: incognito, canReopen: canReopen), id: \.self) { item in
        Button(item.title, systemImage: item.symbol) { actions.menu(item) }
      }
    }
    .capsuleMenuPreview()
    .accessibilityLabel(incognito ? "New Incognito Tab" : "New Tab")
    .accessibilityHint("Touch and hold for more options.")
    .accessibilityActions {
      ForEach(StartPlusMenuItem.items(incognito: incognito, canReopen: canReopen), id: \.self) { item in
        Button(item.title) { actions.menu(item) }
      }
    }
  }
}

struct SharedMorphID: ViewModifier {
  let id: String
  let namespace: Namespace.ID?

  func body(content: Content) -> some View {
    if let namespace {
      content.glassEffectID(id, in: namespace)
    } else {
      content
    }
  }
}

extension View {
  func capsuleMenuPreview() -> some View {
    #if os(iOS)
    contentShape(.contextMenuPreview, .capsule)
    #else
    self
    #endif
  }
}
