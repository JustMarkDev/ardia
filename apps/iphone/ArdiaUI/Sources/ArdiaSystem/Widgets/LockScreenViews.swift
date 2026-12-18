#if os(iOS)
  import ArdiaDesign
  import SwiftUI
  import WidgetKit

  public struct SearchLockScreenCircular: View {
    public var isVoice: Bool
    public var key: LinkKey?

    public init(isVoice: Bool, key: LinkKey?) {
      self.isVoice = isVoice
      self.key = key
    }

    public var body: some View {
      ZStack {
        AccessoryWidgetBackground()
        Image(systemName: isVoice ? "mic.fill" : "magnifyingglass")
          .fixedFont(.init(size: 24, weight: .semibold))
          .dynamicTypeSize(.large)
      }
      .widgetURL((isVoice ? SystemLink.voiceSearch : SystemLink.search(query: nil)).url(signedWith: key))
      .accessibilityElement(children: .ignore)
      .accessibilityLabel(isVoice ? Text("Voice Search") : Text("Search"))
    }
  }

  public struct SearchLockScreenRectangular: View {
    public var key: LinkKey?

    public init(key: LinkKey?) {
      self.key = key
    }

    public var body: some View {
      HStack(spacing: Spacing.tight) {
        Image(systemName: "magnifyingglass")
          .textRole(.title)
          .dynamicTypeSize(.large)
          .frame(width: 38, height: 38)
          .background(.fill.secondary, in: .circle)
          .accessibilityHidden(true)
        VStack(alignment: .leading, spacing: 0) {
          Text("Ardia")
            .textRole(.label)
            .widgetAccentable()
          Text("Search the Web")
            .textRole(.tiny).fontWeight(.regular)
            .lineLimit(2)
            .foregroundStyle(.secondary)
        }
        Spacer(minLength: 0)
      }
      .widgetURL(SystemLink.search(query: nil).url(signedWith: key))
    }
  }

  public struct SearchLockScreenInline: View {
    public var key: LinkKey?

    public init(key: LinkKey?) {
      self.key = key
    }

    public var body: some View {
      Label("Search with Ardia", systemImage: "magnifyingglass")
        .widgetURL(SystemLink.search(query: nil).url(signedWith: key))
    }
  }
#endif
