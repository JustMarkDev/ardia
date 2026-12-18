#if os(iOS)
  import ArdiaDesign
  import SwiftUI

  public struct OpenFallbackView: View {
    let fallback: OpenFallback
    let done: () -> Void

    public init(fallback: OpenFallback, done: @escaping () -> Void) {
      self.fallback = fallback
      self.done = done
    }

    public var body: some View {
      ZStack(alignment: .bottom) {
        Button(action: done) {
          Color.clear.contentShape(.rect)
        }
        .buttonStyle(.ardiaFilled)
        .background(Color.black.opacity(0.32))
        .ignoresSafeArea()
        .accessibilityHidden(true)
        card
      }
      .sensoryFeedback(fallback == .opensLater ? .success : .error, trigger: fallback)
    }

    private var card: some View {
      VStack(spacing: Spacing.medium) {
        ArdiaLogoMark()
          .frame(width: 64, height: 52)
        Text(fallback.message)
          .textRole(.label)
          .multilineTextAlignment(.center)
          .foregroundStyle(SemanticColor.text.scheme.style)
          .fixedSize(horizontal: false, vertical: true)
        Button(action: done) {
          Text("Done")
            .textRole(.label)
            .frame(maxWidth: .infinity, minHeight: 50)
        }
        .buttonStyle(.glassProminent)
        .tint(ColorRoles.brandAccent.color)
        .foregroundStyle(ColorRoles.onBrandAccent.color)
      }
      .padding(Spacing.large)
      .frame(maxWidth: .infinity)
      .background {
        UnevenRoundedRectangle(topLeadingRadius: 32, topTrailingRadius: 32, style: .continuous)
          .fill(SemanticColor.panel.scheme.style)
          .ignoresSafeArea(edges: .bottom)
      }
    }
  }

  #Preview("Opens Later") {
    OpenFallbackView(fallback: .opensLater) {}
  }
#endif
