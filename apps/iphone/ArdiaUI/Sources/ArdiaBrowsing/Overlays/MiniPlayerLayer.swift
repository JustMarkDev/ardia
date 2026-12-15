#if canImport(UIKit)
import ArdiaDesign
import ArdiaShell
import ArdiaWeb
import SwiftUI

enum MiniPlayerSource {
  static func tab(session: WebSession, model: AppModel, preferences: MediaPreferences) -> WebTab? {
    guard preferences.miniPlayer else { return nil }
    let viewingPrivate = MiniPlayerRules.viewingPrivate(
      surface: model.shell.surface,
      selectedIsPrivate: model.selectedTab?.isPrivate,
      incognito: model.isIncognito
    )
    let core = model.tabs.tabs
    let everySpace = model.miniPlayerEverySpace
    let scope = model.spaceScope
    let admitted = session.mediaTab(isPrivate: viewingPrivate) { tab in
      MiniPlayerRules.admits(core.first { $0.id == tab.id }, everySpace: everySpace, scope: scope)
    }
    guard let playing = admitted, playing.state.media != nil else { return nil }
    let shows = MiniPlayerRules.shows(
      mediaTabID: playing.id,
      mediaIsPrivate: playing.isPrivate,
      selectedID: model.selectedTab?.id,
      viewingPrivate: viewingPrivate,
      covered: model.shell.search != nil || model.shell.sheet != nil || model.shell.cover != nil
    )
    return shows ? playing : nil
  }
}

public struct MiniPlayerLayer: View {
  @Environment(AppModel.self) private var model
  @Environment(\.colorScheme) private var appScheme
  @Environment(\.mediaPreferences) private var mediaPreferences
  @Environment(\.dynamicTypeSize) private var dynamicTypeSize
  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  static let showing = Animation.easeOut(duration: 0.18)
  static let leaving = Animation.easeOut(duration: 0.15)
  static let travel: CGFloat = 8

  private let session: WebSession

  public init(session: WebSession = .shared) {
    self.session = session
  }

  public var body: some View {
    let dock = MiniPlayerDock.on(model.shell.surface, browsing: model.miniPlayerDock)
    let playing = MiniPlayerSource.tab(session: session, model: model, preferences: mediaPreferences)
    let card = playing != nil && !dock.hidden
    GeometryReader { proxy in
      let geometry = BarGeometry(
        screen: CGSize(
          width: proxy.size.width + proxy.safeAreaInsets.leading + proxy.safeAreaInsets.trailing,
          height: proxy.size.height + proxy.safeAreaInsets.top + proxy.safeAreaInsets.bottom
        ),
        safeLeading: proxy.safeAreaInsets.leading,
        safeTrailing: proxy.safeAreaInsets.trailing,
        safeBottom: proxy.safeAreaInsets.bottom,
        fontScale: Typography.fontScale(for: dynamicTypeSize)
      )
      ZStack {
        if card, let playing, let media = playing.state.media {
          MiniPlayer(tab: playing, media: media, geometry: geometry, fold: dock.fold) { goTo(playing) }
            .environment(\.colorScheme, scheme(for: playing, dock: dock))
            .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: dock.fold)
            .transition(.asymmetric(
              insertion: arrival.animation(Self.showing),
              removal: arrival.animation(Self.leaving)
            ))
        }
      }
      .frame(width: geometry.screen.width, height: geometry.screen.height)
    }
    .ignoresSafeArea()
    .ignoresSafeArea(.keyboard)
    .onChange(of: card && MiniPlayerRules.cardShows(dock: dock), initial: true) { _, showing in
      if model.isMiniPlayerShowing != showing { model.isMiniPlayerShowing = showing }
    }
  }

  private var arrival: AnyTransition {
    reduceMotion ? .opacity : .opacity.combined(with: .offset(y: Self.travel))
  }

  private func scheme(for playing: WebTab, dock: MiniPlayerDock) -> ColorScheme {
    if playing.isPrivate { return .dark }
    guard let dark = dock.dark else { return appScheme }
    return dark ? .dark : .light
  }

  private func goTo(_ playing: WebTab) {
    if playing.id != model.selectedTab?.id || model.shell.surface != .browsing {
      model.selectTab(id: playing.id)
    } else {
      playing.expandBar()
    }
  }
}
#endif
