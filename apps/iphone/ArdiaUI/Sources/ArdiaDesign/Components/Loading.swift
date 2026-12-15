import SwiftUI

nonisolated public struct LoadingPresentation: Hashable, Sendable {
  public enum Indicator: Hashable, Sendable {
    case none
    case spinner
    case still
  }

  public static let disabledOpacity = 0.4
  public static let idle = LoadingPresentation(isLoading: false, reduceMotion: false)

  public let isLoading: Bool
  public let indicator: Indicator

  public init(isLoading: Bool, reduceMotion: Bool) {
    self.isLoading = isLoading
    indicator = isLoading ? (reduceMotion ? .still : .spinner) : .none
  }

  public var labelOpacity: Double { isLoading ? 0 : 1 }

  public var blocksActivation: Bool { isLoading }

  public func chromeOpacity(isEnabled: Bool) -> Double {
    isEnabled || isLoading ? 1 : Self.disabledOpacity
  }

  public static var accessibilityValue: String { String(localized: "Loading") }
}

extension EnvironmentValues {
  @Entry public var isButtonLoading = false
}

public struct LoadingIndicator: View {
  let indicator: LoadingPresentation.Indicator
  let tint: Color

  public init(_ indicator: LoadingPresentation.Indicator, tint: Color = .primary) {
    self.indicator = indicator
    self.tint = tint
  }

  public var body: some View {
    switch indicator {
    case .none:
      EmptyView()
    case .spinner:
      ProgressView()
        .progressViewStyle(.circular)
        .controlSize(.small)
        .tint(tint)
    case .still:
      Image(systemName: "ellipsis")
        .textRole(.label)
        .foregroundStyle(tint)
    }
  }
}

private struct LoadingModifier: ViewModifier {
  let isLoading: Bool

  func body(content: Content) -> some View {
    content
      .environment(\.isButtonLoading, isLoading)
      .disabled(isLoading)
      .accessibilityValue(isLoading ? Text(LoadingPresentation.accessibilityValue) : Text(verbatim: ""))
      .animation(Motion.fade, value: isLoading)
  }
}

private struct LoadingLabel: ViewModifier {
  @Environment(\.isButtonLoading) private var isLoading
  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  func body(content: Content) -> some View {
    let presentation = LoadingPresentation(isLoading: isLoading, reduceMotion: reduceMotion)
    content
      .loadingConcealed(presentation)
      .overlay {
        LoadingIndicator(presentation.indicator)
          .accessibilityHidden(true)
      }
  }
}

extension View {
  func loadingConcealed(_ presentation: LoadingPresentation) -> some View {
    mask {
      Rectangle()
        .opacity(presentation.labelOpacity)
        .padding(-Spacing.tight)
    }
  }

  public func loading(_ isLoading: Bool) -> some View {
    modifier(LoadingModifier(isLoading: isLoading))
  }

  public func loadingLabel() -> some View {
    modifier(LoadingLabel())
  }
}
