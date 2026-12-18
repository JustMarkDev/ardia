import ArdiaDesign
import SwiftUI

public struct PlaceholderSurface: View {
  let title: String
  let systemImage: String

  @Environment(AppModel.self) private var model

  public init(title: String, systemImage: String) {
    self.title = title
    self.systemImage = systemImage
  }

  public var body: some View {
    ZStack {
      Rectangle().fill(.background).ignoresSafeArea()
      ContentUnavailableView {
        Label(title, systemImage: systemImage)
      } actions: {
        Button("Show Start Page") { model.selectTab(id: nil) }
          .buttonStyle(.glass)
      }
    }
  }
}

public struct PlaceholderStart: View {
  @Environment(AppModel.self) private var model
  @Environment(\.colorScheme) private var scheme
  @Environment(\.searchMorphNamespace) private var morph

  public init() {}

  public var body: some View {
    GeometryReader { proxy in
      let insets = BarInsets(screen: screenSize(proxy), safeBottom: proxy.safeAreaInsets.bottom)
      ZStack(alignment: .bottom) {
        SpaceGradient(look: model.spaceLook, incognito: false, dark: scheme == .dark)
        Image(systemName: "globe")
          .resizable()
          .scaledToFit()
          .fontWeight(.light)
          .frame(width: 56, height: 56)
          .foregroundStyle(.white.opacity(0.9))
          .frame(maxWidth: .infinity, maxHeight: .infinity)
          .accessibilityHidden(true)
        startBar(insets: insets)
          .padding(.horizontal, insets.sideInset(safeSide: max(proxy.safeAreaInsets.leading, proxy.safeAreaInsets.trailing)))
          .padding(.bottom, insets.bottom)
      }
      .ignoresSafeArea()
      .onAppear { model.toastAnchor = .barTop(fromBottom: insets.barTopFromBottom) }
    }
    .ignoresSafeArea(.keyboard)
  }

  private func screenSize(_ proxy: GeometryProxy) -> CGSize {
    CGSize(
      width: proxy.size.width + proxy.safeAreaInsets.leading + proxy.safeAreaInsets.trailing,
      height: proxy.size.height + proxy.safeAreaInsets.top + proxy.safeAreaInsets.bottom
    )
  }

  private func startBar(insets: BarInsets) -> some View {
    GlassEffectContainer(spacing: GlassTokens.barMergeSpacing) {
      HStack(spacing: insets.gap) {
        Button("Tabs", systemImage: "square.on.square") { model.send(.openDeck) }
          .frame(width: BarInsets.control, height: BarInsets.control)
          .clarityGlass(.regular.interactive(), in: .circle)
        Button("New Tab", systemImage: "plus") {
          withAnimation(Motion.layout.animation) {
            model.send(.openSearch(SearchSession(anchor: .startPlus)))
          }
        }
        .fixedFont(.init(size: 18, weight: .medium, cap: DynamicTypeCap.chrome))
        .frame(maxWidth: .infinity, minHeight: BarInsets.control)
        .clarityGlass(.regular.interactive(), in: .capsule)
        .modifier(MorphID(id: SearchAnchorID.startPlus.rawValue, namespace: morph))
        .searchAnchor(.startPlus, shape: .capsule, glyph: .symbol("plus"))
        .accessibilityHint("Touch and hold for more options.")
        Button("Settings", systemImage: "gearshape") { model.send(.present(.settings(page: nil))) }
          .frame(width: BarInsets.control, height: BarInsets.control)
          .clarityGlass(.regular.interactive(), in: .circle)
      }
      .labelStyle(.iconOnly)
      .fixedFont(.init(size: 16, weight: .medium, cap: DynamicTypeCap.chrome))
      .buttonStyle(.ardiaGlyphOnGlass)
      .foregroundStyle(SemanticColor.text.scheme.style)
    }
  }
}

struct MorphID: ViewModifier {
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

public struct PlaceholderSearch: View {
  @Environment(AppModel.self) private var model
  @Environment(\.searchMorphNamespace) private var morph

  public init() {}

  public var body: some View {
    ZStack(alignment: .bottom) {
      Button { model.send(.closeSearch) } label: {
        Color.clear.contentShape(.rect)
      }
      .buttonStyle(.ardiaGlyphOnGlass)
      .background(.thickMaterial)
      .ignoresSafeArea()
      .accessibilityLabel("Close Search")
      Text(model.shell.search?.query.isEmpty == false ? model.shell.search?.query ?? "" : "Search or Enter Address")
        .fixedFont(.searchField)
        .foregroundStyle(SemanticColor.supporting.scheme.style)
        .frame(maxWidth: .infinity, minHeight: 52, alignment: .leading)
        .padding(.horizontal, Spacing.page)
        .clarityGlass(.regular, in: .capsule)
        .modifier(MorphID(id: (model.shell.search?.anchor ?? .startPlus).rawValue, namespace: morph))
        .padding(.horizontal, Spacing.page)
        .padding(.bottom, Spacing.small)
    }
    .accessibilityAddTraits(.isModal)
  }
}

public struct PlaceholderSheet: View {
  let route: SheetRoute
  @Environment(AppModel.self) private var model

  public init(route: SheetRoute) {
    self.route = route
  }

  public var body: some View {
    NavigationStack {
      ContentUnavailableView(route.id, systemImage: "rectangle.stack")
        .toolbar {
          ToolbarItem(placement: .confirmationAction) {
            Button("Done", systemImage: "checkmark") { model.send(.dismissSheet) }
          }
        }
    }
  }
}

public struct PlaceholderCover: View {
  let route: CoverRoute
  @Environment(AppModel.self) private var model

  public init(route: CoverRoute) {
    self.route = route
  }

  public var body: some View {
    ContentUnavailableView {
      Label(route.rawValue, systemImage: "rectangle.portrait")
    } actions: {
      Button("Close") { model.send(.dismissCover) }
        .buttonStyle(.glass)
    }
  }
}

public struct PlaceholderOnboarding: View {
  @Environment(AppModel.self) private var model

  public init() {}

  public var body: some View {
    ContentUnavailableView {
      Label("Welcome to Ardia", systemImage: "sparkles")
    } actions: {
      Button("Continue") { model.send(.finishOnboarding) }
        .buttonStyle(.glassProminent)
    }
    .background(.background)
  }
}
