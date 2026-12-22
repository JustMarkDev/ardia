#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct LinkRow<Subtitle: View>: View {
  let title: String
  let url: String?
  var image: Image? = nil
  @ViewBuilder let subtitle: Subtitle

  @Environment(AppModel.self) private var app: AppModel?
  @Environment(\.dynamicTypeSize) private var typeSize
  @ScaledMetric(relativeTo: .body) private var icon: CGFloat = FaviconSize.row

  var body: some View {
    let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: Spacing.tight)) : AnyLayout(HStackLayout(spacing: Spacing.small))
    layout {
      Favicon(image: image, pageURL: url, isPrivate: app?.isShowingPrivate ?? false, size: min(icon, 40))
      VStack(alignment: .leading, spacing: Spacing.scale[2]) {
        Text(title)
          .textRole(.body)
          .foregroundStyle(SemanticColor.text.scheme.style)
          .lineLimit(typeSize.isAccessibilitySize ? 3 : 1)
        subtitle
          .textRole(.caption)
          .foregroundStyle(SemanticColor.supporting.scheme.style)
          .lineLimit(1)
      }
      .frame(maxWidth: .infinity, alignment: .leading)
    }
    .padding(.vertical, Spacing.hairline)
    .frame(minHeight: HitTarget.minimum)
    .contentShape(.rect)
  }
}

struct LinkPreviewCard: View {
  let title: String
  let url: String
  let host: String
  let isPrivate: Bool

  var body: some View {
    VStack(alignment: .leading, spacing: Spacing.tight) {
      Favicon(image: nil, pageURL: url, isPrivate: isPrivate, size: 32)
      Text(title)
        .textRole(.label)
        .foregroundStyle(SemanticColor.text.scheme.style)
        .lineLimit(3)
      Text(host.isEmpty ? url : host)
        .textRole(.supporting)
        .foregroundStyle(SemanticColor.supporting.scheme.style)
        .lineLimit(1)
    }
    .padding(Spacing.medium)
    .frame(width: 320, alignment: .leading)
    .background(SemanticColor.panel.color)
  }
}

struct LinkMenu<Extra: View>: ViewModifier {
  let title: String
  let url: String
  let host: String
  let open: (() -> Void)?
  @ViewBuilder let extra: Extra

  @Environment(AppModel.self) private var app

  func body(content: Content) -> some View {
    let link = URL(string: url)
    content
      .draggableLink(link)
      .contextMenu {
        if let open {
          Button("Open", systemImage: "arrow.up.forward.square", action: open)
        }
        Button("Copy Link", systemImage: "link") { LibraryPasteboard.copy(url, app: app) }
        if let link {
          ShareLink(item: link) { Label("Share", systemImage: "square.and.arrow.up") }
        }
        extra
      } preview: {
        LinkPreviewCard(title: title, url: url, host: host, isPrivate: app.isShowingPrivate)
      }
  }
}

extension View {
  func linkMenu(title: String, url: String, host: String, open: (() -> Void)? = nil) -> some View {
    modifier(LinkMenu(title: title, url: url, host: host, open: open) { EmptyView() })
  }

  func linkMenu(title: String, url: String, host: String, open: (() -> Void)? = nil, @ViewBuilder extra: () -> some View) -> some View {
    modifier(LinkMenu(title: title, url: url, host: host, open: open, extra: extra))
  }

  @ViewBuilder
  func draggableLink(_ url: URL?) -> some View {
    if let url { draggable(url) } else { self }
  }
}
#endif
