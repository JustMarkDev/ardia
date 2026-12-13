import Foundation

public nonisolated enum SystemRequest: Hashable, Sendable {
  case search(query: String?)
  case voiceSearch
  case incognito
  case open(url: String)
  case macTabs
  case tab(id: String)
}
