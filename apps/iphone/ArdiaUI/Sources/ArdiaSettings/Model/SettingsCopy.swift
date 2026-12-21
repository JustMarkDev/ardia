import ArdiaDesign
import Foundation

nonisolated public struct StatusLine: Hashable, Sendable {
  public var text: String
  public var isWarning: Bool

  public init(_ text: String, isWarning: Bool = false) {
    self.text = text
    self.isWarning = isWarning
  }
}

nonisolated public enum SettingsCopy {
  public static let linksFooter = String(localized: "Links to apps you have, like YouTube or Maps.")
  public static let clearOnExitDetail = String(localized: "When you leave Ardia, this closes all tabs and clears history, archived tabs, cookies and cached files.")
  public static let syncOffSubtitle = String(localized: "Every tab, anywhere.")
  public static let enterRecoveryPhrase = String(localized: "Enter Recovery Phrase")

  public static func syncRow(_ sync: SyncSummary) -> StatusLine {
    switch sync.attention {
    case .folder: StatusLine(String(localized: "Choose Your Sync Folder Again"), isWarning: true)
    case .phrase: StatusLine(enterRecoveryPhrase, isWarning: true)
    case .reset: StatusLine(String(localized: "Out of Sync"), isWarning: true)
    case .stalled: StatusLine(sync.statusText, isWarning: true)
    case .none: sync.isEnabled ? StatusLine(sync.statusText, isWarning: sync.hasOversized) : StatusLine(syncOffSubtitle)
    }
  }

  public static func syncHero(_ sync: SyncSummary) -> StatusLine {
    sync.isEnabled || sync.attention != .none ? syncRow(sync) : StatusLine(String(localized: "Share tabs between your Mac and iPhone."))
  }

  public static func passwordsReady(_ state: PasswordsState) -> String {
    if state.leftOnPhone { return String(localized: "Passwords are still on this iPhone. Remove them in Sync settings.") }
    if state.saveFailed { return String(localized: "Ardia couldn’t save this setting, so filling is still off. Try again.") }
    if state.needsPasscode { return String(localized: "Set a passcode on this iPhone to fill passwords.") }
    if state.lockUnavailable { return String(localized: "Face ID and your passcode can’t be checked right now. Try again later.") }
    if state.needsPairing { return String(localized: "To fill passwords again, turn off sync and connect with the code from your Mac.") }
    return ""
  }

  public static let passwordsFillFooter = String(localized: "Use your Mac’s passwords in regular Ardia tabs only. Requires Face ID or your passcode.")

  public static func offerToSaveFooter(neverSaved: Int) -> String {
    let base = String(localized: "Saved passwords sync to your Mac. No prompts in private tabs.")
    guard neverSaved > 0 else { return base }
    let sites = neverSaved == 1 ? String(localized: "1 site is never offered.") : String(localized: "\(neverSaved.formatted()) sites are never offered.")
    return base + " " + sites
  }

  public static func filterSummary(_ lists: [FilterListRow]) -> String {
    let on = lists.filter(\.isOn)
    let rules = on.reduce(0) { $0 + $1.rules }
    let listWords = on.count == 1 ? String(localized: "1 list") : String(localized: "\(on.count.formatted()) lists")
    let ruleWords = rules == 1 ? String(localized: "1 rule") : String(localized: "\(rules.formatted()) rules")
    return "\(listWords) · \(ruleWords)"
  }

  public static func trustedValue(_ hosts: [String]) -> String {
    hosts.isEmpty ? String(localized: "None") : hosts.count.formatted()
  }

  public static func myFiltersValue(_ text: String) -> String {
    let count = text.split(whereSeparator: \.isNewline).filter { line in
      let trimmed = line.trimmingCharacters(in: .whitespaces)
      return !trimmed.isEmpty && !trimmed.hasPrefix("!")
    }.count
    return count == 0 ? String(localized: "None") : count.formatted()
  }

  public static let macHint = String(localized: "On your Mac: Settings › General › Sync › Connect Another Device.")

  public static func phraseCounter(_ status: PhraseStatus) -> String {
    status.wordCount > status.expectedWords ? String(localized: "too many words") : String(localized: "\(status.wordCount)/\(status.expectedWords) words")
  }

  public static func phraseFooter(_ status: PhraseStatus) -> StatusLine {
    if status.isValid { return StatusLine(String(localized: "All \(status.expectedWords) words check out.")) }
    if !status.unknownWordIndexes.isEmpty || status.wordCount == status.expectedWords {
      return StatusLine(String(localized: "Invalid recovery phrase. Check for typos."), isWarning: true)
    }
    if status.wordCount > status.expectedWords { return StatusLine(String(localized: "A recovery phrase has \(status.expectedWords) words."), isWarning: true) }
    return StatusLine(macHint)
  }

  public static func clarityValue(_ stored: Double, locale: Locale = .autoupdatingCurrent) -> String {
    GlassClarity(stored).title(locale: locale)
  }

  public static func searchEngineName(_ id: String, engines: [SearchEngineRow]) -> String {
    engines.first { $0.id == id }?.name ?? id.capitalized
  }

  public static func permissionSummary(_ kinds: [String]) -> String {
    let names = kinds.map { kind in
      switch kind {
      case "camera": String(localized: "Camera")
      case "microphone": String(localized: "Microphone")
      case "location": String(localized: "Location")
      default: kind.capitalized
      }
    }
    return ClearDataCopy.joined(names)
  }

  public static func restoreListsMessage(customCount: Int) -> String {
    guard customCount > 0 else { return String(localized: "uBlock Origin’s default lists turn back on and the rest turn off.") }
    if customCount == 1 {
      return String(localized: "uBlock Origin’s default lists turn back on, the rest turn off, and 1 list you added will be removed.")
    }
    return String(localized: "uBlock Origin’s default lists turn back on, the rest turn off, and \(customCount.formatted()) lists you added will be removed.")
  }

  public static func addListProblem(_ text: String) -> String? {
    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !trimmed.isEmpty else { return nil }
    if case .failure(let refusal) = CustomFilterList.address(trimmed) { return refusal.message }
    return nil
  }
}
