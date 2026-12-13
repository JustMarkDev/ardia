#if canImport(UIKit)
import ArdiaDesign
import ArdiaShell
import ArdiaWeb
import SwiftUI

struct BrowseForMeRoot: View {
  @Environment(AppModel.self) private var model
  @State private var request: BrowseForMeRequest?
  @State private var session: ResearchSession?

  var body: some View {
    Group {
      if let session {
        ResearchView(session: session, actions: actions)
      } else if request?.kind == .settings {
        NavigationStack {
          BrowseForMeSettingsView(openLink: openLink)
            .toolbar {
              ToolbarItem(placement: .confirmationAction) {
                Button(String(localized: "Done"), role: .close) { model.send(.dismissCover) }
              }
            }
        }
      } else {
        Color(uiColor: .systemBackground).ignoresSafeArea()
      }
    }
    .onAppear(perform: begin)
    .onDisappear(perform: end)
  }

  private var actions: ResearchActions {
    ResearchActions(
      done: { model.send(.dismissCover) },
      openSource: { url in leave(opening: url.absoluteString, source: .typed) },
      searchWeb: { query in
        guard let address = model.core.omnibox?.resolve(query) else { return }
        leave(opening: address, source: .typed)
      },
      openLink: openLink
    )
  }

  private func begin() {
    guard request == nil, let latest = BrowseForMeRequests.shared.latest else {
      if request == nil { model.send(.dismissCover) }
      return
    }
    request = latest
    if case .browse(let query, let isPrivate) = latest.kind {
      session = BrowseForMe.shared.session(for: latest.id, query: query, isPrivate: isPrivate)
    }
  }

  private func end() {
    if let session { BrowseForMe.shared.closed(session) }
    if let request { BrowseForMeRequests.shared.finish(request) }
  }

  private func openLink(_ url: URL) {
    leave(opening: url.absoluteString, source: .typed)
  }

  private func leave(opening address: String, source: UrlSource) {
    guard let validated = try? model.core.validateExternalUrl(address, source: source) else {
      model.haptics.play(.error)
      return
    }
    if let session { BrowseForMe.shared.leaving(session) }
    let isPrivate = session?.isPrivate ?? model.isIncognito
    model.send(.dismissCover)
    model.openPage(validated, isPrivate: isPrivate)
  }
}

struct ResearchActions {
  var done: () -> Void
  var openSource: (URL) -> Void
  var searchWeb: (String) -> Void
  var openLink: (URL) -> Void
}
#endif
