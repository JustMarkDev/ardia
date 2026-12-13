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
          .font(.system(size: 56, weight: .light))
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
          .glassEffect(.regular.interactive(), in: .circle)
        Button("New Tab", systemImage: "plus") {
          withAnimation(Motion.layout.animation) {
            model.send(.openSearch(SearchSession(anchor: .startPlus)))
          }
        }
        .font(.system(size: 18, weight: .medium))
        .frame(maxWidth: .infinity, minHeight: BarInsets.control)
        .glassEffect(.regular.interactive(), in: .capsule)
        .modifier(MorphID(id: SearchAnchorID.startPlus.rawValue, namespace: morph))
        .searchAnchor(.startPlus, shape: .capsule, glyph: .symbol("plus"))
        .accessibilityHint("Touch and hold for more options.")
        Button("Settings", systemImage: "gearshape") { model.send(.present(.settings(page: nil))) }
          .frame(width: BarInsets.control, height: BarInsets.control)
          .glassEffect(.regular.interactive(), in: .circle)
      }
      .labelStyle(.iconOnly)
      .font(.system(size: 16, weight: .medium))
      .buttonStyle(.ardiaGlyphOnGlass)
      .foregroundStyle(.primary)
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
      Rectangle()
        .fill(.thickMaterial)
        .ignoresSafeArea()
        .onTapGesture { model.send(.closeSearch) }
        .accessibilityLabel("Close Search")
        .accessibilityAddTraits(.isButton)
      Text(model.shell.search?.query.isEmpty == false ? model.shell.search?.query ?? "" : "Search or Enter Address")
        .fixedFont(.searchField)
        .foregroundStyle(.secondary)
        .frame(maxWidth: .infinity, minHeight: 52, alignment: .leading)
        .padding(.horizontal, Spacing.page)
        .glassEffect(.regular, in: .capsule)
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
