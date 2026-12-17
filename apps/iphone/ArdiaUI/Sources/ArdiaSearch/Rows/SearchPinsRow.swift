import ArdiaDesign
import ArdiaShell
import SwiftUI

nonisolated enum PinMetrics {
  static let face: CGFloat = HitTarget.minimum
  static let corner: CGFloat = Radius.control
  static let column: CGFloat = 80
  static let spacing: CGFloat = Spacing.page
  static let side: CGFloat = Spacing.page

  static func columns(width: CGFloat) -> Int {
    max(Int(((width - 2 * side + spacing) / column).rounded(.down)), 1)
  }
}

struct SearchPinsRow: View {
  let pins: [OmniboxPin]
  let width: CGFloat
  let showsTitles: Bool
  let menusLive: Bool
  let open: (PinnedLink) -> Void
  let copyLink: (String) -> Void
  let share: (String) -> Void

  var body: some View {
    let shown = Array(pins.prefix(PinMetrics.columns(width: width)))
    HStack(spacing: PinMetrics.spacing) {
      ForEach(shown) { pin in
        tile(pin)
          .frame(maxWidth: .infinity)
      }
    }
    .padding(.horizontal, PinMetrics.side)
    .padding(.top, Spacing.hairline)
    .padding(.bottom, Spacing.tight)
  }

  @ViewBuilder
  private func tile(_ pin: OmniboxPin) -> some View {
    switch pin.kind {
    case .link(let url):
      Button { open(PinnedLink(key: pin.id, url: url)) } label: { face(pin) }
        .buttonStyle(.ardiaFilled)
        .draggableLink(url)
        .contextMenu {
          Button("Open", systemImage: "arrow.up.forward") { open(PinnedLink(key: pin.id, url: url)) }
          Button("Copy Link", systemImage: "link") { copyLink(url) }
          Button("Share", systemImage: "square.and.arrow.up") { share(url) }
        }
        .accessibilityLabel(pin.title)
    case .folder(let links):
      face(pin)
        .overlay {
          if menusLive {
            Menu {
              ForEach(links, id: \.url) { link in
                Button(link.title) { open(PinnedLink(key: PinnedLink.folderKey(pin: pin.id, url: link.url), url: link.url)) }
              }
            } label: {
              Color.clear.contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityLabel(pin.title)
            .accessibilityHint("Shows the tabs in this folder.")
          }
        }
        .accessibilityElement(children: .contain)
    }
  }

  private func face(_ pin: OmniboxPin) -> some View {
    VStack(spacing: Spacing.hairline) {
      Group {
        switch pin.kind {
        case .link(let url):
          Favicon(image: nil, pageURL: url, size: PinMetrics.face)
        case .folder:
          RoundedRectangle(cornerRadius: PinMetrics.corner, style: .continuous)
            .fill(.primary.opacity(0.08))
            .overlay {
              Image(systemName: "folder.fill")
                .font(.system(size: 22))
                .foregroundStyle(.secondary)
            }
        }
      }
      .frame(width: PinMetrics.face, height: PinMetrics.face)
      .clipShape(.rect(cornerRadius: PinMetrics.corner, style: .continuous))
      if showsTitles {
        Text(pin.title)
          .font(.caption.weight(.medium))
          .foregroundStyle(.secondary)
          .lineLimit(1)
      }
    }
  }
}
