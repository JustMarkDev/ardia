#if canImport(UIKit)
import ArdiaDesign
import SwiftUI
import UIKit

public struct SummaryStage: View {
  let phase: SummaryPhase
  let title: String
  let host: String
  let isPrivate: Bool
  let snapshot: UIImage?
  let look: SpaceLook
  let safeTop: CGFloat
  let share: (String) -> Void
  let close: () -> Void

  @Environment(\.colorScheme) private var scheme
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var bloomTurns = false
  @State private var isCalm = false
  @State private var pulse = false

  public init(
    phase: SummaryPhase, title: String, host: String, isPrivate: Bool,
    snapshot: UIImage? = nil, look: SpaceLook = SpaceLook(preset: .neutral), safeTop: CGFloat = 0,
    share: @escaping (String) -> Void, close: @escaping () -> Void
  ) {
    self.phase = phase
    self.title = title
    self.host = host
    self.isPrivate = isPrivate
    self.snapshot = snapshot
    self.look = look
    self.safeTop = safeTop
    self.share = share
    self.close = close
  }

  private var dark: Bool { isPrivate || scheme == .dark }

  private var activeOutline: PageSummaryOutline {
    switch phase {
    case .reading, .unavailable: PageSummaryOutline()
    case .writing(let text): PageSummaryOutline(text, finished: false)
    case .done(let result): result.outline
    }
  }

  private var isStreaming: Bool {
    if case .writing = phase { return true }
    return false
  }

  private var isDone: Bool {
    if case .done = phase { return true }
    return false
  }

  private var isSettled: Bool {
    switch phase {
    case .done, .unavailable: true
    case .reading: false
    case .writing: !activeOutline.isEmpty
    }
  }

  private var bloomColors: [Color] {
    SpaceInk.startGradient(for: look, dark: dark, incognito: isPrivate).map { RGBA($0).color } + [RGBA(look.swatch).color]
  }

  private var accent: SpaceAccent {
    SpaceInk.accent(for: look, dark: dark)
  }

  public var body: some View {
    ZStack(alignment: .bottom) {
      ScrollView {
        VStack(spacing: isSettled ? Spacing.large : Spacing.section) {
          if let snapshot {
            foldedHeader(snapshot)
          }
          content
        }
        .frame(maxWidth: 560, alignment: .leading)
        .padding(.horizontal, Spacing.large)
        .padding(.top, safeTop + (isSettled ? Spacing.medium : 64))
        .padding(.bottom, 120)
        .frame(maxWidth: .infinity)
      }
      .scrollIndicators(.hidden)
      .scrollEdgeEffectStyle(.soft, for: .bottom)
      .onScrollGeometryChange(for: CGFloat.self) { $0.contentOffset.y + $0.contentInsets.top } action: { _, offset in
        if offset < -100, isSettled {
          close()
        }
      }
      footer
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity)
    .background { backdrop }
    .gesture(
      MagnifyGesture()
        .onEnded { value in
          if value.magnification > 1.25 { close() }
        }
    )
    .incognitoGlassScheme(isPrivate)
    .accessibilityAddTraits(.isModal)
    .onAppear {
      bloomTurns = true
      pulse = true
    }
    .onChange(of: isSettled) { _, settled in
      guard settled, !isCalm else { return }
      withAnimation(reduceMotion ? Motion.fade : .easeOut(duration: 2).delay(0.4)) {
        isCalm = true
      }
    }
    .onChange(of: isDone) { _, done in
      if done { UIAccessibility.post(notification: .announcement, argument: String(localized: "Summary ready")) }
    }
    .accessibilityAction(.escape, close)
  }

  private var backdrop: some View {
    SpaceGradient(look: look, incognito: isPrivate, dark: dark)
      .overlay(alignment: .top) {
        ZStack {
          bloom(bloomColors)
            .rotationEffect(.degrees(bloomTurns ? 360 : 0))
            .animation(reduceMotion ? nil : .linear(duration: 5).repeatForever(autoreverses: false), value: bloomTurns)
          bloom(bloomColors.reversed())
            .rotationEffect(.degrees(bloomTurns ? -360 : 0))
            .animation(reduceMotion ? nil : .linear(duration: 8).repeatForever(autoreverses: false), value: bloomTurns)
            .offset(x: -140, y: -160)
            .opacity(0.32)
        }
        .frame(height: 500)
        .opacity(isCalm ? 0.12 : (dark ? 0.8 : 0.9))
      }
      .clipped()
      .ignoresSafeArea()
      .accessibilityHidden(true)
  }

  private func bloom(_ colors: [Color]) -> some View {
    ZStack {
      ForEach(Array(colors.enumerated()), id: \.offset) { index, color in
        let angle = Double(index) / Double(max(colors.count, 1)) * 2 * .pi
        Ellipse()
          .fill(color)
          .frame(width: 240, height: 200)
          .offset(x: cos(angle) * 96, y: sin(angle) * 78)
      }
    }
    .frame(width: 420, height: 360)
    .blur(radius: 64)
    .padding(80)
    .drawingGroup()
    .scaleEffect(1.7)
  }

  @ViewBuilder
  private func foldedHeader(_ image: UIImage) -> some View {
    let aspect = max(image.size.width / max(image.size.height / 2, 1), 0.7)
    let cardWidth: CGFloat = isSettled ? 220 : 250
    let cardHeight = min(cardWidth / aspect, isSettled ? 210 : 240)
    VStack(spacing: Spacing.small) {
      if !title.isEmpty {
        Text(title)
          .textRole(.caption).fontWeight(.semibold)
          .foregroundStyle(SemanticColor.supporting.scheme.style)
          .lineLimit(1)
          .multilineTextAlignment(.center)
          .padding(.horizontal, Spacing.medium)
      }
      Button(action: close) {
        SummaryFoldCardView(image: image, wobbling: !isSettled)
          .frame(width: cardWidth, height: cardHeight)
          .contentShape(.rect)
      }
      .buttonStyle(.ardiaGlyphOnGlass)
      .accessibilityLabel(String(localized: "Back to \(host)"))
    }
    .frame(maxWidth: .infinity)
    .animation(reduceMotion ? Motion.fade : .spring(response: 0.65, dampingFraction: 0.95), value: isSettled)
  }

  @ViewBuilder
  private var content: some View {
    switch phase {
    case .reading:
      loading
    case .writing:
      if activeOutline.isEmpty {
        loading
      } else {
        outlineView(activeOutline, note: nil, isComplete: false, streaming: true)
      }
    case .done(let result):
      outlineView(result.outline, note: result.note, isComplete: result.isComplete, streaming: false)
    case .unavailable(let reason):
      ContentUnavailableView(reason.title, systemImage: "sparkle", description: Text(reason.message))
        .padding(.top, snapshot == nil ? 120 : Spacing.large)
    }
  }

  private func outlineView(_ outline: PageSummaryOutline, note: String?, isComplete: Bool, streaming: Bool) -> some View {
    VStack(alignment: .leading, spacing: Spacing.large) {
      if snapshot == nil, !title.isEmpty {
        Text(title)
          .textRole(.caption).fontWeight(.semibold)
          .foregroundStyle(SemanticColor.supporting.scheme.style)
          .lineLimit(2)
      }
      if let lead = outline.lead {
        Text(lead)
          .textRole(.body)
          .foregroundStyle(SemanticColor.text.scheme.style)
          .contentTransition(.interpolate)
          .modifier(SummaryArrival())
      }
      ForEach(outline.rows) { row in
        HStack(alignment: .top, spacing: Spacing.small) {
          Image(systemName: Self.symbol(row.symbol))
            .textRole(.badge).bold()
            .dynamicTypeSize(.large)
            .foregroundStyle(RGBA(accent.onFill).color)
            .frame(width: 24, height: 24)
            .background(RGBA(accent.fill).color, in: .circle)
            .accessibilityHidden(true)
          VStack(alignment: .leading, spacing: Spacing.tight) {
            if let label = row.label {
              Text(label)
                .textRole(.label)
                .foregroundStyle(SemanticColor.text.scheme.style)
            }
            Text(row.info)
              .textRole(.body)
              .foregroundStyle(SemanticColor.supporting.scheme.style)
              .contentTransition(.interpolate)
          }
        }
        .padding(.leading, Spacing.hairline)
        .accessibilityElement(children: .combine)
        .modifier(SummaryArrival())
      }
      if streaming {
        HStack(spacing: Spacing.tight) {
          Image(systemName: "sparkle")
            .textRole(.caption)
            .foregroundStyle(RGBA(accent.glyph).color)
            .scaleEffect(pulse && !reduceMotion ? 1.15 : 0.85)
            .opacity(pulse ? 1 : 0.4)
            .animation(reduceMotion ? nil : .easeInOut(duration: 0.9).repeatForever(autoreverses: true), value: pulse)
          Text(String(localized: "Summarizing…"))
            .textRole(.caption)
            .foregroundStyle(SemanticColor.supporting.scheme.style)
        }
        .padding(.top, Spacing.tight)
        .transition(.opacity)
      }
      if let note {
        if isComplete {
          Text(note)
            .textRole(.caption).foregroundStyle(SemanticColor.supporting.scheme.style)
            .modifier(SummaryArrival())
        } else {
          Label(note, systemImage: "exclamationmark.circle")
            .textRole(.caption).fontWeight(.medium)
            .foregroundStyle(SemanticColor.supporting.scheme.style)
            .modifier(SummaryArrival())
        }
      }
    }
    .textSelection(.enabled)
    .animation(reduceMotion ? Motion.fade : .smooth(duration: 0.25), value: outline)
    .animation(Motion.fade, value: isDone)
    .accessibilityElement(children: .contain)
    .accessibilityLabel(Text("Summary"))
  }

  static func symbol(_ name: String?) -> String {
    guard let name, UIImage(systemName: name) != nil else { return "sparkle" }
    return name
  }

  private var loading: some View {
    VStack(spacing: Spacing.small) {
      if snapshot == nil, !title.isEmpty {
        Text(title).textRole(.caption).fontWeight(.semibold).lineLimit(2).multilineTextAlignment(.center)
      }
      HStack(spacing: Spacing.tight) {
        Image(systemName: "sparkle")
          .textRole(.supporting)
          .foregroundStyle(RGBA(accent.glyph).color)
          .scaleEffect(pulse && !reduceMotion ? 1.18 : 0.86)
          .opacity(pulse ? 1 : 0.45)
          .animation(reduceMotion ? nil : .easeInOut(duration: 0.9).repeatForever(autoreverses: true), value: pulse)
        Text(String(localized: "Summarizing…"))
          .textRole(.body).fontWeight(.medium)
          .foregroundStyle(SemanticColor.supporting.scheme.style)
      }
    }
    .frame(maxWidth: .infinity)
    .padding(.top, snapshot == nil ? 220 : Spacing.medium)
    .transition(.opacity.combined(with: .scale(scale: 0.9)))
  }

  private var shareableText: String? {
    if case .done(let result) = phase { result.sharedText(title: title) } else { nil }
  }

  private var footer: some View {
    GlassEffectContainer(spacing: Spacing.tight) {
      HStack(spacing: Spacing.tight) {
        Button { if let text = shareableText { share(text) } } label: {
          Image(systemName: "square.and.arrow.up")
            .textRole(.title).fontWeight(.regular)
            .frame(minWidth: HitTarget.control, minHeight: HitTarget.control)
        }
        .buttonStyle(.ardiaGlyphOnGlass)
        .clarityGlass(.regular.interactive(), in: .circle)
        .opacity(shareableText == nil ? 0.3 : 1)
        .disabled(shareableText == nil)
        .accessibilityLabel(String(localized: "Share Summary"))
        Button(action: close) {
          HStack(spacing: 6) {
            Image(systemName: "sparkle")
              .textRole(.badge).bold()
              .foregroundStyle(RGBA(accent.glyph).color)
            Text(String(localized: "Back to \(host)")).textRole(.supporting).fontWeight(.medium).lineLimit(1)
          }
          .padding(.horizontal, Spacing.page)
          .frame(maxWidth: .infinity, minHeight: HitTarget.control)
        }
        .buttonStyle(.ardiaGlyphOnGlass)
        .clarityGlass(.regular.interactive(), in: .capsule)
        Button(action: close) {
          Image(systemName: "xmark")
            .textRole(.body).fontWeight(.medium)
            .frame(minWidth: HitTarget.control, minHeight: HitTarget.control)
        }
        .buttonStyle(.ardiaGlyphOnGlass)
        .clarityGlass(.regular.interactive(), in: .circle)
        .accessibilityLabel(String(localized: "Close Summary"))
      }
    }
    .padding(.horizontal, Spacing.large)
    .padding(.bottom, 21.5)
  }
}

private struct SummaryArrival: ViewModifier {
  @State private var arrived = false
  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  func body(content: Content) -> some View {
    content
      .opacity(arrived ? 1 : 0)
      .blur(radius: arrived || reduceMotion ? 0 : 14)
      .offset(y: arrived || reduceMotion ? 0 : -10)
      .onAppear {
        withAnimation(reduceMotion ? Motion.fade : .spring(response: 0.65, dampingFraction: 0.96)) {
          arrived = true
        }
      }
  }
}
#endif
