#if canImport(UIKit) && canImport(AuthenticationServices) && canImport(WebKit)
import Foundation
import Observation

@Observable
public final class BrowseForMe {
  public static let shared = BrowseForMe()

  public let chatGPT = ChatGPTAccount()
  public private(set) var session: ResearchSession?
  @ObservationIgnored private var openedRequest: UUID?

  private init() {}

  public func session(for request: UUID, query: String, isPrivate: Bool) -> ResearchSession {
    if openedRequest == request, let session { return session }
    TalkToMe.shared.close()
    session?.cancel()
    let made = ResearchSession(query: query, isPrivate: isPrivate, chatGPT: chatGPT)
    openedRequest = request
    session = made
    made.start()
    return made
  }

  public func closed(_ ended: ResearchSession) {
    TalkToMe.shared.close(ended)
    ended.cancel()
    guard session === ended else { return }
    session = nil
    openedRequest = nil
  }

  public func leaving(_ current: ResearchSession) {
    TalkToMe.shared.close()
    current.cancel()
  }
}
#endif
