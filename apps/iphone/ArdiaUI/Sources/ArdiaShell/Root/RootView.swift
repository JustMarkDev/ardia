import ArdiaDesign
import Combine
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

public struct RootView: View {
  @Bindable var model: AppModel
  let features: ShellFeatures

  @Namespace private var searchMorph
  @Namespace private var presentationMorph
  @SceneStorage("ardia.shell") private var storedShell: Data?
  @Environment(\.scenePhase) private var scenePhase
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.deckTransition) private var deckTransition
  @Environment(\.colorScheme) private var colorScheme
  @State private var restored = false
  @State private var container = ContainerGeometry(screen: .zero, insets: EdgeInsets())

  public init(model: AppModel, features: ShellFeatures = .placeholders) {
    self.model = model
    self.features = features
  }

  private var profileTint: Color? {
    guard !model.spaceLook.isNeutral else { return nil }
    let dark = model.preferredDark ?? (colorScheme == .dark)
    return RGBA(SpaceInk.accent(for: model.spaceLook, dark: dark).ink).color
  }

  public var body: some View {
    ZStack {
      if !model.shell.isOnboarding {
        surface
          .zIndex(0)
      }
      if !model.shell.isOnboarding {
        features.miniPlayer()
          .zIndex(0.5)
      }
      if model.shell.search != nil && !model.shell.isOnboarding {
        features.search()
          .transition(.asymmetric(insertion: .identity, removal: .opacity))
          .zIndex(1)
      }
      toastLayer
        .zIndex(4)
      if model.shell.isOnboarding {
        features.onboarding()
          .transition(.opacity)
          .zIndex(3)
      }
    }
    .animation(isDeckMoving ? nil : Motion.fade, value: model.shell.surface)
    .animation(Motion.fade, value: model.holdsStartForHydration)
    .animation(model.shell.search == nil ? Motion.fade : Motion.snap.animation(reduceMotion: reduceMotion), value: model.shell.search != nil)
    .overlayPreferenceValue(SearchAnchorPreferenceKey.self) { sources in
      GeometryReader { proxy in
        let resolved = sources.mapValues { $0.resolved(in: proxy) }
        Color.clear
          .onChange(of: resolved, initial: true) { _, anchors in
            if model.searchAnchors != anchors { model.searchAnchors = anchors }
          }
      }
      .ignoresSafeArea()
      .allowsHitTesting(false)
      .accessibilityHidden(true)
    }
    .privacyCover(model)
    .tint(profileTint)
    .environment(model)
    .environment(\.haptics, model.haptics)
    .environment(\.searchMorphNamespace, searchMorph)
    .environment(\.presentationNamespace, presentationMorph)
    .sheet(item: sheetBinding, onDismiss: { model.send(.sheetDismissed) }) { route in
      features.sheet(route)
        .modifier(ZoomFromSource(source: model.presentationSource(for: .sheet(route)), namespace: presentationMorph))
        .privacyCover(model)
        .tint(profileTint)
        .environment(model)
        .environment(\.haptics, model.haptics)
        .preferredColorScheme(model.preferredDark.map { $0 ? .dark : .light })
    }
    #if os(iOS)
    .fullScreenCover(item: coverBinding, onDismiss: { model.send(.coverDismissed) }) { route in
      features.cover(route)
        .modifier(ZoomFromSource(source: model.presentationSource(for: .cover(route)), namespace: presentationMorph))
        .privacyCover(model)
        .tint(profileTint)
        .environment(model)
        .environment(\.haptics, model.haptics)
        .preferredColorScheme(model.preferredDark.map { $0 ? .dark : .light })
    }
    #endif
    .onOpenURL { url in model.receive(url: url) }
    .onContinueUserActivity(NSUserActivityTypeBrowsingWeb) { activity in model.receive(userActivity: activity) }
    .onChange(of: scenePhase, initial: true) { _, phase in model.scenePhaseChanged(phase) }
    .onChange(of: model.restoration) { _, restoration in
      if restored { storedShell = restoration.encoded() }
    }
    #if canImport(UIKit)
    .onReceive(NotificationCenter.default.publisher(for: UIApplication.didReceiveMemoryWarningNotification)) { _ in
      model.didReceiveMemoryWarning()
    }
    .onReceive(NotificationCenter.default.publisher(for: UIApplication.protectedDataWillBecomeUnavailableNotification)) { _ in
      model.protectedDataWillBecomeUnavailable()
    }
    #endif
    .onAppear {
      guard !restored else { return }
      model.restore(ShellRestoration.decode(storedShell))
      restored = true
      model.handle(.resync)
    }
    .task { await model.listen() }
    .task { await releaseHydrationHold() }
  }

  private func releaseHydrationHold() async {
    guard model.awaitingHydration else { return }
    try? await Task.sleep(for: AppModel.hydrationWait)
    guard !Task.isCancelled else { return }
    model.stopAwaitingHydration()
  }

  private var isDeckMoving: Bool {
    guard let deckTransition else { return false }
    return deckTransition.phase != .idle
  }

  private var surface: some View {
    let current = model.shell.surface
    let layered = isDeckMoving && current != .start
    return ZStack {
      if current == .start {
        if model.holdsStartForHydration {
          SpaceGradient(look: model.spaceLook, incognito: model.isIncognito, dark: colorScheme == .dark)
            .ignoresSafeArea()
            .accessibilityHidden(true)
            .transition(.opacity)
        } else {
          features.start()
            .transition(.opacity)
        }
      }
      if current == .deck || layered {
        features.deck()
          .transition(.opacity)
      }
      if current == .browsing || layered {
        features.browsing()
          .allowsHitTesting(current != .deck)
          .transition(.opacity)
      }
    }
  }

  private var toastLayer: some View {
    GeometryReader { proxy in
      ToastHost(
        center: model.toasts,
        anchor: model.toastAnchor,
        miniPlayerShowing: model.isMiniPlayerShowing,
        keyboardHeight: max(proxy.safeAreaInsets.bottom - container.insets.bottom, 0),
        screen: container.screen,
        safeArea: container.insets
      )
      .ignoresSafeArea()
    }
    .background {
      Color.clear
        .onGeometryChange(for: ContainerGeometry.self) { proxy in
          ContainerGeometry(
            screen: CGSize(
              width: proxy.size.width + proxy.safeAreaInsets.leading + proxy.safeAreaInsets.trailing,
              height: proxy.size.height + proxy.safeAreaInsets.top + proxy.safeAreaInsets.bottom
            ),
            insets: proxy.safeAreaInsets
          )
        } action: { geometry in
          container = geometry
        }
        .ignoresSafeArea(.keyboard)
    }
  }

  private var sheetBinding: Binding<SheetRoute?> {
    Binding(
      get: { model.shell.sheet },
      set: { route in if route == nil { model.send(.dismissSheet) } }
    )
  }

  private var coverBinding: Binding<CoverRoute?> {
    Binding(
      get: { model.shell.cover },
      set: { route in if route == nil { model.send(.dismissCover) } }
    )
  }
}

nonisolated struct ContainerGeometry: Equatable {
  var screen: CGSize
  var insets: EdgeInsets
}

#Preview("Start") {
  RootView(model: .preview())
}

#Preview("Deck Placeholder") {
  RootView(model: .preview(surface: .deck))
}
