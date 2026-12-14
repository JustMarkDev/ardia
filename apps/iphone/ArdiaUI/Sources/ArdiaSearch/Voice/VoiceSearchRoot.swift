import ArdiaDesign
import ArdiaShell
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

public struct VoiceSearchRoot: View {
  @Environment(AppModel.self) private var model
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var voice = VoiceSearchModel()

  public init() {}

  public var body: some View {
    ZStack {
      Color.black.opacity(0.92).ignoresSafeArea()
      VStack(spacing: Spacing.section) {
        Spacer(minLength: 0)
        icon
        transcript
        if case .listening = voice.phase { waveform }
        Spacer(minLength: 0)
        buttons
      }
      .padding(.horizontal, Spacing.medium)
      .padding(.bottom, Spacing.medium)
      .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
    .overlay(alignment: .topTrailing) {
      Button("Cancel") { dismiss() }
        .buttonStyle(.glass)
        .padding(Spacing.medium)
    }
    .environment(\.colorScheme, .dark)
    .task { await voice.start() }
    .onDisappear { voice.cancel() }
  }

  private var icon: some View {
    StartIconImage()
      .frame(width: 104, height: 104)
      .clipShape(.rect(cornerRadius: 104 * 0.225, style: .continuous))
      .padding(5)
      .background(ColorRoles.appIconFill.color, in: .rect(cornerRadius: 104 * 0.225 + 5, style: .continuous))
      .shadow(color: .black.opacity(0.18), radius: 24, y: 12)
      .scaleEffect(reduceMotion ? 1 : 0.92 + voice.level * 0.16)
      .animation(Motion.snap.animation, value: voice.level)
      .accessibilityHidden(true)
  }

  @ViewBuilder
  private var transcript: some View {
    switch voice.phase {
    case .denied:
      VStack(spacing: Spacing.small) {
        Text("Speech and Mic permissions required.").font(.title2.weight(.semibold))
        Text("Allow Microphone and Speech Recognition for Ardia in Settings to search with your voice.")
          .font(.body)
          .foregroundStyle(.white.opacity(0.8))
      }
      .multilineTextAlignment(.center)
      .foregroundStyle(.white)
    case .unavailable(let problem):
      Text(problem.message)
        .font(.title2.weight(.semibold))
        .multilineTextAlignment(.center)
        .foregroundStyle(.white)
    default:
      Text(voice.transcript.isEmpty ? "Listening…" : voice.transcript)
        .font(.title2.weight(.semibold))
        .multilineTextAlignment(.center)
        .foregroundStyle(voice.transcript.isEmpty ? Color.white.opacity(0.85) : .white)
        .padding(.horizontal, Spacing.medium)
        .padding(.vertical, Spacing.small)
        .background(.black.opacity(0.18), in: .rect(cornerRadius: Radius.panel, style: .continuous))
        .contentTransition(.opacity)
        .animation(Motion.fade, value: voice.transcript)
        .accessibilityAddTraits(.updatesFrequently)
    }
  }

  private var waveform: some View {
    HStack(spacing: Spacing.hairline) {
      ForEach(0..<24, id: \.self) { index in
        let wobble = 0.6 + 0.4 * abs(sin(Double(index) * 1.7))
        Capsule()
          .fill(.white.opacity(0.85))
          .frame(width: 4, height: 48)
          .scaleEffect(y: reduceMotion ? 6 / 48 : min(48, 6 + voice.level * wobble * 38) / 48)
      }
    }
    .frame(height: 48)
    .animation(Motion.snap.animation, value: voice.level)
    .accessibilityHidden(true)
  }

  @ViewBuilder
  private var buttons: some View {
    HStack(spacing: Spacing.small) {
      switch voice.phase {
      case .listening, .requesting:
        Button("Done", systemImage: "stop.fill") { voice.stop() }
      case .denied:
        Button("Open Settings", systemImage: "gear") { openSettings() }
      default:
        if voice.transcript.isEmpty {
          Button("Try Again", systemImage: "mic.fill") { Task { await voice.start() } }
        } else {
          Button("Search", systemImage: "magnifyingglass") { search() }
          if SearchInput.typed(voice.transcript).count >= 3 {
            Button("Browse for Me", systemImage: "sparkle.magnifyingglass") { browseForMe() }
          }
        }
      }
    }
    .buttonStyle(.glass)
    .controlSize(.extraLarge)
    .frame(minHeight: 50)
  }

  private func search() {
    let text = SearchInput.typed(voice.transcript)
    guard !text.isEmpty else { return }
    let query = SearchQuery(core: model.core, incognito: model.isIncognito)
    guard let url = query.searchURL(for: text) else { return }
    model.send(.dismissCover)
    model.openPage(url, isPrivate: model.isIncognito)
  }

  private func browseForMe() {
    let text = SearchInput.typed(voice.transcript)
    voice.cancel()
    guard BrowseForMeRequests.shared.browse(text, isPrivate: model.isIncognito) else { return }
    model.send(.presentCover(.browseForMe))
  }

  private func dismiss() {
    voice.cancel()
    model.send(.dismissCover)
  }

  private func openSettings() {
    #if canImport(UIKit)
    if let url = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(url) }
    #endif
  }
}
