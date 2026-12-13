#if canImport(WebKit) && canImport(AuthenticationServices)
import Foundation
import Observation
import FoundationModels

@MainActor
@Observable
public final class ResearchSession: Identifiable {
  public enum Phase: Equatable {
    case searching
    case reading(done: Int, total: Int)
    case writing
    case done
    case needsChatGPT(note: String?)
    case failed(String)
  }

  public enum Writer: Equatable {
    case chatGPT
    case onDevice
    case excerpts
  }

  static let responseTokens = 650
  static let instructionTokens = 260
  static let charactersPerToken = 3
  static let readConcurrency = 3
  static let chatGPTCharacterBudget = 24_000

  struct PageRead: Sendable {
    var index: Int
    var content: ReadableContent?
  }

  public let id = UUID()
  public let query: String
  public let chatGPT: ChatGPTAccount?
  public private(set) var phase: Phase = .searching
  public private(set) var links: [ResearchLink] = []
  public private(set) var sources: [ResearchSource] = []
  public private(set) var answer = ""
  public private(set) var writer: Writer?
  public private(set) var note: String?
  public private(set) var chatGPTFellBack = false
  public private(set) var stoppedEarly = false
  public private(set) var refusedPrivateAddress = false
  @ObservationIgnored private var settledOnce = false
  public let isPrivate: Bool
  @ObservationIgnored public var onSettled: ((ResearchSession) -> Void)?

  @ObservationIgnored private var task: Task<Void, Never>?
  @ObservationIgnored private var isCancelled = false
  @ObservationIgnored private let loader: ResearchPageLoader

  public init(query: String, isPrivate: Bool, chatGPT: ChatGPTAccount? = nil) {
    self.query = query
    self.isPrivate = isPrivate
    loader = ResearchPageLoader()
    self.chatGPT = chatGPT
  }

  public var isFinished: Bool {
    switch phase {
    case .done, .needsChatGPT, .failed: true
    default: false
    }
  }

  public func start() {
    guard task == nil, !isCancelled else { return }
    task = Task { await run() }
  }

  public func retry() {
    task?.cancel()
    task = nil
    phase = .searching
    links = []
    sources = []
    answer = ""
    writer = nil
    note = nil
    chatGPTFellBack = false
    stoppedEarly = false
    settledOnce = false
    start()
  }

  public func rewrite() {
    guard !isCancelled else { return }
    guard !sources.isEmpty, isFinished else { return retry() }
    task?.cancel()
    refusedPrivateAddress = false
    answer = ""
    writer = nil
    note = nil
    chatGPTFellBack = false
    stoppedEarly = false
    phase = .writing
    task = Task {
      do {
        try await write()
        try Task.checkCancellation()
        finish()
        settle(includeRefusals: false)
      } catch {}
    }
  }

  public func stopEarly() {
    guard phase == .writing else { return }
    task?.cancel()
    task = nil
    loader.finish()
    stoppedEarly = true
    phase = .done
    settle(includeRefusals: !settledOnce)
  }

  public func cancel() {
    isCancelled = true
    task?.cancel()
    task = nil
    loader.finish()
  }

  public func source(_ number: Int) -> ResearchSource? {
    sources.first { $0.id == number }
  }

  private func run() async {
    do {
      links = try await loader.searchLinks(for: query)
      try Task.checkCancellation()
      guard !links.isEmpty else {
        loader.finish()
        phase = .failed(String(localized: "Couldn’t find pages for this search."))
        return settle()
      }
      sources = try await readSources(links)
      loader.finish()
      guard !sources.isEmpty else {
        phase = .failed(String(localized: "Couldn’t read any of the pages for this search."))
        return settle()
      }
      phase = .writing
      try await write()
      try Task.checkCancellation()
      finish()
      settle()
    } catch is CancellationError {
      loader.finish()
    } catch {
      loader.finish()
      phase = .failed(String(localized: "Couldn’t reach the web. Check your connection and try again."))
      settle()
    }
  }

  private func settle(includeRefusals: Bool = true) {
    guard isFinished, !Task.isCancelled else { return }
    settledOnce = true
    refusedPrivateAddress = includeRefusals ? loader.takeRefusedPrivateAddress() : false
    onSettled?(self)
  }

  private func finish() {
    guard phase == .writing else { return }
    phase = .done
  }

  private func readSources(_ links: [ResearchLink]) async throws -> [ResearchSource] {
    let wanted = min(ResearchSearch.resultLimit, links.count)
    phase = .reading(done: 0, total: wanted)
    var pages: [Int: ReadableContent] = [:]
    let loader = loader
    let concurrency = Self.readConcurrency
    await withTaskGroup(of: PageRead.self) { group in
      var next = 0
      var inFlight = 0
      func schedule() {
        while next < links.count, inFlight < concurrency, pages.count + inFlight < wanted {
          let index = next
          let link = links[index]
          group.addTask { PageRead(index: index, content: await loader.read(link)) }
          next += 1
          inFlight += 1
        }
      }
      schedule()
      while let read = await group.next() {
        inFlight -= 1
        if let content = read.content, Self.isReadable(content) { pages[read.index] = content }
        phase = .reading(done: min(pages.count, wanted), total: wanted)
        schedule()
      }
    }
    try Task.checkCancellation()
    var sources: [ResearchSource] = []
    for (index, link) in links.enumerated() {
      guard let page = pages[index] else { continue }
      let host = link.url.host()?.replacingOccurrences(of: "www.", with: "") ?? link.url.absoluteString
      sources.append(ResearchSource(
        id: sources.count + 1,
        url: link.url,
        title: page.title.isEmpty ? link.title : page.title,
        siteName: page.siteName.isEmpty ? host : page.siteName,
        paragraphs: page.paragraphs
      ))
    }
    return sources
  }

  static func isReadable(_ content: ReadableContent) -> Bool {
    content.paragraphs.reduce(0) { $0 + $1.count } >= ResearchDigest.minimumSourceCharacters
  }

  private func write() async throws {
    let model = SystemLanguageModel.default
    chatGPTFellBack = false
    var problem: String?
    if let chatGPT, chatGPT.isConnected {
      do {
        let prompt = ResearchDigest.prompt(query: query, sources: sources, characterBudget: Self.chatGPTCharacterBudget)
        _ = try await chatGPT.streamAnswer(instructions: ResearchDigest.instructions, prompt: prompt) {
          guard !self.stoppedEarly else { return }
          if !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            self.writer = .chatGPT
          }
          self.answer = $0
        }
        try Task.checkCancellation()
        guard !stoppedEarly else { return }
        writer = .chatGPT
        return
      } catch is CancellationError {
        throw CancellationError()
      } catch {
        try Task.checkCancellation()
        guard !stoppedEarly else { return }
        answer = ""
        writer = nil
        chatGPTFellBack = true
        problem = (error as? ChatGPTFailure ?? .network).message
      }
    }
    guard case .available = model.availability else {
      unanswered(problem: problem, note: Self.unavailableNote(model.availability), isMomentary: false)
      return
    }
    let budget = max((model.contextSize - Self.responseTokens - Self.instructionTokens) * Self.charactersPerToken, 2000)
    for share in [budget, budget / 2] {
      do {
        try await stream(model: model, characterBudget: share)
        try Task.checkCancellation()
        guard !stoppedEarly else { return }
        guard answer.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
          writer = .onDevice
          return
        }
        answer = ""
        writer = nil
      } catch is CancellationError {
        throw CancellationError()
      } catch {
        try Task.checkCancellation()
        guard !stoppedEarly else { return }
        answer = ""
        writer = nil
      }
    }
    unanswered(problem: problem, note: String(localized: "Apple Intelligence couldn’t answer this one."), isMomentary: true)
  }

  private func stream(model: SystemLanguageModel, characterBudget: Int) async throws {
    let session = LanguageModelSession(model: model, instructions: ResearchDigest.instructions)
    let prompt = ResearchDigest.prompt(query: query, sources: sources, characterBudget: characterBudget)
    let options = GenerationOptions(temperature: 0.3, maximumResponseTokens: Self.responseTokens)
    for try await snapshot in session.streamResponse(to: prompt, options: options) {
      try Task.checkCancellation()
      guard !stoppedEarly else { return }
      if !snapshot.content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
        writer = .onDevice
      }
      answer = snapshot.content
    }
  }

  private func unanswered(problem: String?, note: String?, isMomentary: Bool) {
    guard !stoppedEarly else { return }
    let quoted = ResearchExcerpts.answer(query: query, sources: sources)
    let explained = [problem, note].compactMap(\.self).joined(separator: " ")
    if !quoted.isEmpty {
      answer = quoted
      writer = .excerpts
      self.note = explained.isEmpty ? nil : explained
      return
    }
    let tryAgain = String(localized: "Try again.")
    if chatGPT?.isConnected == true {
      phase = .failed(problem ?? [note, tryAgain].compactMap(\.self).joined(separator: " "))
    } else if isMomentary {
      phase = .failed([problem, note, tryAgain].compactMap(\.self).joined(separator: " "))
    } else {
      phase = .needsChatGPT(note: explained.isEmpty ? nil : explained)
    }
  }

  static func unavailableNote(_ availability: SystemLanguageModel.Availability) -> String? {
    switch availability {
    case .unavailable(.deviceNotEligible):
      String(localized: "This iPhone can’t run Apple Intelligence.")
    case .unavailable(.appleIntelligenceNotEnabled):
      String(localized: "Turn on Apple Intelligence in Settings to have this iPhone write answers.")
    case .unavailable(.modelNotReady):
      String(localized: "Apple Intelligence is still downloading to this iPhone. Browse again when it’s ready.")
    default:
      nil
    }
  }
}
#endif
