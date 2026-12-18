import Foundation
import FoundationModels

@MainActor public protocol PageSummarizing: AnyObject {
  var isEnabled: Bool { get }
  func summarize(_ content: ReadableContent, onPartial: @escaping @MainActor (String) -> Void) async -> PageSummaryResult?
}

extension PageSummarizing {
  public func availability() -> SummaryUnavailable? {
    isEnabled ? nil : .turnedOff
  }
}

public final class OnDeviceSummarizer: PageSummarizing {
  public static let enabledKey = "pageSummaries.enabled"
  static let responseTokens = 320
  static let instructionTokens = 120
  static let charactersPerToken = 3

  private let defaults: UserDefaults
  private let enabledOverride: (() -> Bool)?

  public init(defaults: UserDefaults = .standard, isEnabled: (() -> Bool)? = nil) {
    self.defaults = defaults
    self.enabledOverride = isEnabled
  }

  public var isEnabled: Bool { enabledOverride?() ?? defaults.bool(forKey: Self.enabledKey) }

  public func summarize(_ content: ReadableContent, onPartial: @escaping @MainActor (String) -> Void) async -> PageSummaryResult? {
    let model = SystemLanguageModel.default
    guard case .available = model.availability else {
      return Self.quote(content, reason: Self.unavailableReason(model.availability))
    }
    let budget = max((model.contextSize - Self.responseTokens - Self.instructionTokens) * Self.charactersPerToken, 2000)
    for share in [budget, budget / 2] {
      var text = ""
      do {
        let session = LanguageModelSession(model: model, instructions: PageSummaryDigest.instructions)
        let options = GenerationOptions(temperature: 0.2, maximumResponseTokens: Self.responseTokens)
        for try await snapshot in session.streamResponse(to: PageSummaryDigest.prompt(content, characterBudget: share), options: options) {
          try Task.checkCancellation()
          text = snapshot.content
          onPartial(text)
        }
        guard !PageSummaryOutline(text).isEmpty else { continue }
        return PageSummaryResult(
          text: text, writer: .onDevice,
          note: String(localized: "Written on this iPhone by Apple Intelligence. Nothing left the phone.")
        )
      } catch {
        if Task.isCancelled { return nil }
        let shown = PageSummaryOutline.wholeLines(text)
        if !PageSummaryOutline(shown).isEmpty {
          return PageSummaryResult(
            text: shown, writer: .onDevice,
            note: String(localized: "Apple Intelligence stopped before it finished, so this summary is incomplete. Nothing left the phone."),
            isComplete: false
          )
        }
      }
    }
    if Task.isCancelled { return nil }
    return Self.quote(content, reason: String(localized: "Apple Intelligence couldn’t summarize this page, so here are its key lines."))
  }

  static func quote(_ content: ReadableContent, reason: String) -> PageSummaryResult? {
    let text = PageSummaryDigest.excerpts(content)
    guard !PageSummaryOutline(excerpts: text).isEmpty else { return nil }
    return PageSummaryResult(text: text, writer: .excerpts, note: reason)
  }

  static func unavailableReason(_ availability: SystemLanguageModel.Availability) -> String {
    switch availability {
    case .unavailable(.appleIntelligenceNotEnabled):
      String(localized: "Turn on Apple Intelligence in Settings for a written summary. Until then, here are the page’s key lines.")
    case .unavailable(.modelNotReady):
      String(localized: "Apple Intelligence is still downloading. Until it’s ready, here are the page’s key lines.")
    default:
      String(localized: "This iPhone can’t run Apple Intelligence, so here are the page’s key lines.")
    }
  }
}
