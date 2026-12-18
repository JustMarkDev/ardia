#if canImport(UIKit)
import ArdiaDesign
import ArdiaShell
import ArdiaWeb
import SwiftUI

struct MiniPlayerSource {
  let model: AppModel
  let preferences: MediaPreferences

  private let selectedID: String?
  let pageID: String?
  let viewingPrivate: Bool

  init(model: AppModel, preferences: MediaPreferences) {
    self.model = model
    self.preferences = preferences
    let selected = model.selectedTab
    selectedID = selected?.id
    pageID = MiniPlayerRules.pageID(surface: model.shell.surface, selectedID: selected?.id)
    viewingPrivate = MiniPlayerRules.viewingPrivate(surface: model.shell.surface, selectedIsPrivate: selected?.isPrivate, incognito: model.isIncognito)
  }

  var covered: Bool { model.shell.search != nil || model.shell.sheet != nil || model.shell.cover != nil }

  private func admits(_ tab: WebTab) -> Bool {
    MiniPlayerRules.admits(model.tabs.tabs.first { $0.id == tab.id }, everySpace: model.miniPlayerEverySpace, scope: model.spaceScope)
  }

  func audio(in session: WebSession) -> WebTab? {
    let isCovered = covered
    guard preferences.miniPlayer, !isCovered else { return nil }
    let audio = session.mediaTab(isPrivate: viewingPrivate) { tab in
      guard let media = tab.state.media else { return false }
      return MiniPlayerRules.usesAudioControls(media) && admits(tab)
    }
    guard let tab = audio,
      MiniPlayerRules.shows(mediaTabID: tab.id, mediaIsPrivate: tab.isPrivate, selectedID: selectedID, viewingPrivate: viewingPrivate, covered: isCovered)
    else { return nil }
    return tab
  }

  func allowsVideo(_ tab: WebTab) -> Bool {
    MiniPlayerRules.allowsAutomaticVideo(tab.state.media, preferences: preferences) && tab.isPrivate == viewingPrivate
      && tab.id != pageID && !tab.state.isMiniPlayerDismissed && admits(tab)
  }
}

public struct MiniPlayerLayer: View {
  @Environment(AppModel.self) private var model
  @Environment(\.colorScheme) private var appScheme
  @Environment(\.mediaPreferences) private var mediaPreferences
  @Environment(\.dynamicTypeSize) private var dynamicTypeSize
  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  @State private var floating: WebTab?
  private let session: WebSession

  public init(session: WebSession = .shared) {
    self.session = session
  }

  public var body: some View {
    let dock = MiniPlayerDock.on(model.shell.surface, browsing: model.miniPlayerDock)
    let source = MiniPlayerSource(model: model, preferences: mediaPreferences)
    let video = floating.flatMap { $0.state.isFloatingVideo && source.allowsVideo($0) ? $0 : nil }
    let playing = video == nil && !dock.hidden ? source.audio(in: session) : nil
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
        if let playing, let media = playing.state.media {
          MiniPlayer(tab: playing, media: media, width: min(geometry.row.width, MiniPlayer.maxWidth), fold: dock.fold) { goTo(playing) }
            .environment(\.colorScheme, scheme(for: playing, dock: dock))
            .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: dock.fold)
            .id(playing.id)
            .transition(arrival)
        }
      }
      .animation(Motion.handoff.animation(reduceMotion: reduceMotion), value: playing?.id)
      .position(x: geometry.row.midX, y: geometry.barTop - MiniPlayer.gap - MiniPlayer.height / 2)
      .frame(width: geometry.screen.width, height: geometry.screen.height)
      .ignoresSafeArea()
      ZStack(alignment: .topLeading) {
        if let video {
          let hidden = source.covered || video.state.media?.inPictureInPicture == true
          FloatingVideo(tab: video, available: proxy.size) { goTo(video) }
            .id(video.id)
            .opacity(hidden ? 0 : 1)
            .animation(Motion.fade, value: hidden)
            .allowsHitTesting(!hidden)
            .accessibilityHidden(hidden)
            .transition(videoTransition)
        }
      }
      .animation(reduceMotion ? Motion.fade : .spring(response: 0.34, dampingFraction: 0.88), value: video?.id)
      .id(source.viewingPrivate)
      .transition(.identity)
    }
    .ignoresSafeArea(.keyboard)
    .onChange(of: source.pageID) { previous, _ in
      guard let previous, let tab = session.existingTab(previous), let media = tab.state.media,
        media.state == .playing, !media.inPictureInPicture, source.allowsVideo(tab)
      else { return }
      floating?.stopFloatingVideo()
      tab.floatVideo()
      floating = tab
    }
    .onChange(of: video == nil ? floating?.id : nil) { _, invalid in
      guard let invalid, floating?.id == invalid else { return }
      floating?.stopFloatingVideo()
      floating = nil
    }
    .onDisappear {
      floating?.stopFloatingVideo()
      floating = nil
    }
    .onChange(of: playing != nil && MiniPlayerRules.cardShows(dock: dock), initial: true) { _, showing in
      if model.isMiniPlayerShowing != showing { model.isMiniPlayerShowing = showing }
    }
  }

  private var videoTransition: AnyTransition {
    guard !reduceMotion else { return .opacity }
    return .asymmetric(
      insertion: .scale(scale: 0.78, anchor: .topTrailing).combined(with: .opacity),
      removal: .scale(scale: 0.84, anchor: .topTrailing).combined(with: .opacity).animation(.easeOut(duration: 0.2))
    )
  }

  private var arrival: AnyTransition {
    guard !reduceMotion else { return .opacity }
    let rise = AnyTransition.opacity.combined(with: .scale(scale: 0.92, anchor: .bottom)).combined(with: .offset(y: Spacing.tight))
    return .asymmetric(insertion: rise, removal: rise.animation(Motion.contentHide.animation))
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
