import ArdiaDesign
import ArdiaShell
import SwiftUI

struct SearchPinsRow: View {
  let pins: [OmniboxPin]
  let wraps: Bool
  let menusLive: Bool
  let placement: RowPlacement
  let actions: SearchPinActions

  @Environment(\.colorScheme) private var scheme

  var body: some View {
    VStack(spacing: 0) {
      ForEach(pins) { pin in
        row(pin)
      }
    }
  }

  @ViewBuilder
  private func row(_ pin: OmniboxPin) -> some View {
    switch pin.kind {
    case .link(let url):
      let link = PinnedLink(key: pin.id, url: url)
      Button { actions.open(link) } label: {
        label(title: pin.title.isEmpty ? SearchRow.host(of: url) : pin.title, url: url)
      }
      .buttonStyle(.ardiaRow)
      .containerShape(.rect(cornerRadius: RowMetrics.corner))
      .draggableLink(url)
      .contextMenu {
        Button("Open", systemImage: "arrow.up.forward") { actions.open(link) }
        Button("Copy Link", systemImage: "link") { actions.copyLink(url) }
        Button("Share", systemImage: "square.and.arrow.up") { actions.share(url) }
      }
    case .folder(let links):
      let folder = label(title: pin.title, url: nil)
      if menusLive {
        Menu {
          ForEach(links, id: \.url) { link in
            Button(link.title) {
              actions.open(PinnedLink(key: PinnedLink.folderKey(pin: pin.id, url: link.url), url: link.url))
            }
          }
        } label: {
          folder
        }
        .menuIndicator(.hidden)
        .buttonStyle(.ardiaRow)
        .containerShape(.rect(cornerRadius: RowMetrics.corner))
        .accessibilityHint("Shows the tabs in this folder.")
      } else {
        folder
      }
    }
  }

  private func label(title: String, url: String?) -> some View {
    SearchRowLabel(
      title: Text(title),
      detail: nil,
      symbol: url == nil ? "folder" : nil,
      pageURL: url,
      incognito: false,
      wraps: wraps,
      leadingInset: placement.leadingInset,
      trailingInset: url == nil ? placement.accessoryInset : placement.textTrailing,
      trailing: disclosure(shown: url == nil)
    )
    .accessibilityLabel(title)
  }

  @ViewBuilder
  private func disclosure(shown: Bool) -> some View {
    if shown {
      Image(systemName: "chevron.up.chevron.down")
        .textRole(.tiny)
        .foregroundStyle(SearchInk.color(SearchInk.tertiary, scheme: scheme, incognito: false))
        .frame(width: RowMetrics.trailingSlot)
        .accessibilityHidden(true)
    }
  }
}
