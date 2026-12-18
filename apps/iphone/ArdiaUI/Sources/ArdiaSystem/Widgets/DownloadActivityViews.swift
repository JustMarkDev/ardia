#if os(iOS)
  import AppIntents
  import ArdiaDesign
  import SwiftUI

  public struct DownloadLockScreenView: View {
    let attributes: DownloadActivityAttributes
    let state: DownloadActivityAttributes.ContentState
    let isStale: Bool

    public init(attributes: DownloadActivityAttributes, state: DownloadActivityAttributes.ContentState, isStale: Bool) {
      self.attributes = attributes
      self.state = state
      self.isStale = isStale
    }

    public var body: some View {
      VStack(alignment: .leading, spacing: Spacing.tight) {
        HStack(spacing: 10) {
          DownloadGlyph(phase: state.phase)
            .textRole(.title).fontWeight(.regular)
          VStack(alignment: .leading, spacing: Spacing.scale[2]) {
            Text(verbatim: state.phase == .running ? attributes.title : state.detail ?? attributes.title)
              .textRole(.label)
              .lineLimit(1)
            if let subtitle = state.phase == .running ? attributes.site : state.phase == .done ? attributes.title : nil {
              Text(verbatim: subtitle)
                .textRole(.supporting)
                .foregroundStyle(.secondary)
                .lineLimit(1)
            }
          }
        }
        DownloadProgressRow(attributes: attributes, state: state, isStale: isStale)
      }
    }
  }

  public struct DownloadProgressRow: View {
    let attributes: DownloadActivityAttributes
    let state: DownloadActivityAttributes.ContentState
    let isStale: Bool

    public init(attributes: DownloadActivityAttributes, state: DownloadActivityAttributes.ContentState, isStale: Bool) {
      self.attributes = attributes
      self.state = state
      self.isStale = isStale
    }

    private var caption: Text? {
      if isStale { return Text("Open Ardia to see its progress") }
      return Text(verbatim: state.progressText)
    }

    public var body: some View {
      if state.phase == .running {
        HStack(spacing: Spacing.small) {
          VStack(alignment: .leading, spacing: Spacing.hairline) {
            if let fraction = state.fraction {
              ProgressView(value: fraction)
            }
            if let caption {
              caption
                .textRole(.tiny).fontWeight(.regular).monospacedDigit()
                .foregroundStyle(.secondary)
            }
          }
          Button(intent: CancelDownloadIntent(downloadID: attributes.downloadID)) {
            Text("Cancel")
          }
          .buttonStyle(.bordered)
          .accessibilityLabel(Text("Cancel Download \(attributes.title)"))
        }
      }
    }
  }

  public struct DownloadRing: View {
    let state: DownloadActivityAttributes.ContentState

    public init(state: DownloadActivityAttributes.ContentState) {
      self.state = state
    }

    public var body: some View {
      if state.phase == .running, let fraction = state.fraction {
        ZStack {
          Circle().stroke(.white.opacity(0.25), lineWidth: 3)
          Circle()
            .trim(from: 0, to: fraction)
            .stroke(.tint, style: StrokeStyle(lineWidth: 3, lineCap: .round))
            .rotationEffect(.degrees(-90))
        }
        .frame(width: 18, height: 18)
        .accessibilityLabel(Text(fraction, format: .percent.precision(.fractionLength(0))))
      } else {
        DownloadGlyph(phase: state.phase)
      }
    }
  }

  public struct DownloadGlyph: View {
    let phase: DownloadActivityAttributes.Phase

    public init(phase: DownloadActivityAttributes.Phase) {
      self.phase = phase
    }

    public var body: some View {
      switch phase {
      case .running: Image(systemName: "arrow.down.circle.fill").foregroundStyle(.tint)
      case .done: Image(systemName: "checkmark.circle.fill").foregroundStyle(.green)
      case .failed: Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange)
      }
    }
  }
#endif
