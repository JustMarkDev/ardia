#if canImport(UIKit)
import ArdiaDesign
import SwiftUI
import UIKit

public struct SummaryStage: View {
  let phase: SummaryPhase
  let title: String
  let host: String
  let isPrivate: Bool
  let share: (String) -> Void
  let close: () -> Void

  public init(phase: SummaryPhase, title: String, host: String, isPrivate: Bool, share: @escaping (String) -> Void, close: @escaping () -> Void) {
    self.phase = phase
    self.title = title
    self.host = host
    self.isPrivate = isPrivate
    self.share = share
    self.close = close
  }

  public var body: some View {
    ZStack(alignment: .bottom) {
      backdrop
      ScrollView {
        content
          .frame(maxWidth: 560, alignment: .leading)
          .padding(Spacing.large)
          .padding(.top, 40)
          .padding(.bottom, 100)
          .frame(maxWidth: .infinity)
      }
      .scrollEdgeEffectStyle(.soft, for: .bottom)
      footer
    }
    .incognitoGlassScheme(isPrivate)
    .accessibilityAddTraits(.isModal)
    .onChange(of: isDone) { _, done in
      if done { UIAccessibility.post(notification: .announcement, argument: String(localized: "Summary ready")) }
    }
    .accessibilityAction(.escape, close)
  }

  private var backdrop: some View {
    ZStack {
      Color(uiColor: .systemBackground)
      Circle().fill(Color.accentColor.opacity(0.35)).frame(width: 240, height: 200).blur(radius: 64).scaleEffect(1.7).offset(x: -80, y: -220)
      Circle().fill(Color.purple.opacity(0.3)).frame(width: 240, height: 200).blur(radius: 64).scaleEffect(1.7).offset(x: 100, y: 240)
    }
    .ignoresSafeArea()
    .accessibilityHidden(true)
  }

  private var isDone: Bool {
    if case .done = phase { return true }
    return false
  }

  @ViewBuilder
  private var content: some View {
    switch phase {
    case .reading:
      loading
    case .writing(let text):
      outlineView(PageSummaryOutline(text, finished: false), note: nil, isComplete: true)
    case .done(let result):
      outlineView(result.outline, note: result.note, isComplete: result.isComplete)
    case .unavailable(let reason):
      ContentUnavailableView(reason.title, systemImage: "sparkle", description: Text(reason.message))
        .padding(.top, 120)
    }
  }

  private func outlineView(_ outline: PageSummaryOutline, note: String?, isComplete: Bool) -> some View {
    VStack(alignment: .leading, spacing: Spacing.large) {
      Text(title).font(.footnote.weight(.semibold)).foregroundStyle(.secondary).lineLimit(2)
      if let lead = outline.lead {
        Text(lead)
          .font(.body)
          .foregroundStyle(.primary.opacity(0.82))
          .transition(.opacity)
      }
      ForEach(outline.rows) { row in
        HStack(alignment: .top, spacing: Spacing.small) {
          Image(systemName: Self.symbol(row.symbol))
            .font(.system(size: 11, weight: .bold))
            .foregroundStyle(.white)
            .frame(width: 24, height: 24)
            .background(Color.accentColor, in: .circle)
            .accessibilityHidden(true)
          VStack(alignment: .leading, spacing: 7) {
            if let label = row.label {
              Text(label)
                .font(.body.weight(.semibold))
                .foregroundStyle(.primary.opacity(0.88))
            }
            Text(row.info)
              .font(.body)
              .foregroundStyle(.primary.opacity(0.72))
          }
        }
        .padding(.leading, Spacing.hairline)
        .accessibilityElement(children: .combine)
        .transition(.opacity)
      }
      if let note {
        if isComplete {
          Text(note)
            .font(.footnote).foregroundStyle(.secondary)
            .transition(.opacity)
        } else {
          Label(note, systemImage: "exclamationmark.circle")
            .font(.footnote.weight(.medium))
            .foregroundStyle(.primary.opacity(0.78))
            .transition(.opacity)
        }
      }
    }
    .textSelection(.enabled)
    .animation(Motion.fade, value: outline)
    .animation(Motion.fade, value: isDone)
    .accessibilityElement(children: .contain)
    .accessibilityLabel(Text("Summary"))
  }

  static func symbol(_ name: String?) -> String {
    guard let name, UIImage(systemName: name) != nil else { return "sparkle" }
    return name
  }

  private var loading: some View {
    VStack(spacing: 10) {
      Text(title).font(.footnote.weight(.semibold)).lineLimit(2).multilineTextAlignment(.center)
      Text(String(localized: "Summarizing…")).font(.headline.weight(.medium)).foregroundStyle(.secondary)
    }
    .frame(maxWidth: .infinity)
    .padding(.top, 220)
  }

  private var shareableText: String? {
    if case .done(let result) = phase { result.sharedText(title: title) } else { nil }
  }


  private var footer: some View {
    GlassEffectContainer(spacing: Spacing.tight) {
      HStack(spacing: Spacing.tight) {
        Button { if let text = shareableText { share(text) } } label: {
          Image(systemName: "square.and.arrow.up").font(.title3).frame(minWidth: 48, minHeight: 48)
        }
        .buttonStyle(.ardiaGlyphOnGlass)
        .glassEffect(.regular.interactive(), in: .circle)
        .opacity(shareableText == nil ? 0.3 : 1)
        .disabled(shareableText == nil)
        .accessibilityLabel(String(localized: "Share Summary"))
        Button(action: close) {
          HStack(spacing: 6) {
            Image(systemName: "sparkle").font(.caption2.weight(.bold))
            Text(String(localized: "Back to \(host)")).font(.subheadline.weight(.medium)).lineLimit(1)
          }
          .padding(.horizontal, Spacing.page)
          .frame(maxWidth: .infinity, minHeight: 48)
        }
        .buttonStyle(.ardiaGlyphOnGlass)
        .glassEffect(.regular.interactive(), in: .capsule)
        Button(action: close) {
          Image(systemName: "xmark").font(.body.weight(.medium)).frame(minWidth: 48, minHeight: 48)
        }
        .buttonStyle(.ardiaGlyphOnGlass)
        .glassEffect(.regular.interactive(), in: .circle)
        .accessibilityLabel(String(localized: "Close Summary"))
      }
    }
    .padding(.horizontal, Spacing.large)
    .padding(.bottom, 21.5)
  }
}
#endif
