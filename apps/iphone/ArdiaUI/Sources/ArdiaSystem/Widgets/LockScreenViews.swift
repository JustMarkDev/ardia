#if os(iOS)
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
          .font(.system(size: 24, weight: .semibold))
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
      HStack(spacing: 8) {
        Image(systemName: "magnifyingglass")
          .font(.system(size: 20, weight: .semibold))
          .frame(width: 38, height: 38)
          .background(.fill.secondary, in: .circle)
          .accessibilityHidden(true)
        VStack(alignment: .leading, spacing: 0) {
          Text("Ardia")
            .font(.headline)
            .widgetAccentable()
          Text("Search the Web")
            .font(.caption)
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
