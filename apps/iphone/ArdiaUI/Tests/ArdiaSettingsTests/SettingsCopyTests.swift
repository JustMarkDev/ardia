import Foundation
import Testing
@testable import ArdiaSettings

@Suite struct ClearDataCopyTests {
  @Test func titleNamesWhatClearsAndWhen() {
    #expect(ClearDataCopy.title(ClearChoice(), range: .today) == "Clear History and Cache from today?")
    #expect(ClearDataCopy.title(ClearChoice(history: true, cache: true, cookies: true), range: .lastHour) == "Clear History, Cache, and Cookies from the last hour?")
  }

  @Test func archivedTabsOnlyClearForAllTime() {
    let choice = ClearChoice(history: false, cache: false, cookies: false, archive: true)
    #expect(choice.effective(for: .today).isEmpty)
    #expect(ClearDataCopy.title(choice, range: .allTime) == "Clear Archived Tabs from all time?")
    #expect(ClearDataCopy.footer(choice, range: .today, syncs: false) == "Choose what to clear.")
  }

  @Test func footerWarnsAboutSigningOut() {
    let footer = ClearDataCopy.footer(ClearChoice(history: true, cache: false, cookies: true), range: .today, syncs: true)
    #expect(footer == "History clears from this iPhone. Your Mac’s history stays on your Mac. Clearing cookies signs you out of websites.")
    #expect(ClearDataCopy.message(ClearChoice()) == "Open tabs stay open, and you stay signed in to websites.")
  }

  @Test func detailPairsNamesWithTheRange() {
    #expect(ClearDataCopy.detail(ClearChoice(), range: .today) == "History and Cache · Today")
  }

  @Test func rangeStartsAtLocalMidnight() throws {
    var calendar = Calendar(identifier: .gregorian)
    calendar.timeZone = try #require(TimeZone(identifier: "Europe/Lisbon"))
    let now = try #require(calendar.date(from: DateComponents(year: 2026, month: 12, day: 9, hour: 15)))
    #expect(ClearRange.lastHour.since(now: now, calendar: calendar) == now.addingTimeInterval(-3600))
    #expect(ClearRange.today.since(now: now, calendar: calendar) == calendar.date(from: DateComponents(year: 2026, month: 12, day: 9)))
    #expect(ClearRange.todayAndYesterday.since(now: now, calendar: calendar) == calendar.date(from: DateComponents(year: 2026, month: 12, day: 8)))
    #expect(ClearRange.allTime.since(now: now, calendar: calendar) == nil)
  }
}

@Suite struct StatusWordsTests {
  @Test func syncRowWordsPerState() {
    #expect(SettingsCopy.syncRow(.off) == StatusLine("Every tab, anywhere."))
    #expect(SettingsCopy.syncRow(SyncSummary(isEnabled: true, attention: .folder)) == StatusLine("Choose Your Sync Folder Again", isWarning: true))
    #expect(SettingsCopy.syncRow(SyncSummary(isEnabled: true, attention: .phrase)).text == "Enter Recovery Phrase")
    #expect(SettingsCopy.syncRow(SyncSummary(isEnabled: true, attention: .reset)).text == "Out of Sync")
    #expect(SettingsCopy.syncRow(SyncSummary(isEnabled: true, attention: .stalled, statusText: "Not syncing")) == StatusLine("Not syncing", isWarning: true))
    #expect(SettingsCopy.syncRow(SyncSummary(isEnabled: true, statusText: "Synced Just Now", hasOversized: true)).isWarning)
  }

  @Test func passwordsSwitchHasNoSubtitleOnARoutineStateAndKeepsEveryWarning() {
    #expect(SettingsCopy.passwordsReady(PasswordsState(enabled: true, count: 1)) == "")
    #expect(SettingsCopy.passwordsReady(PasswordsState(enabled: true, count: 1200)) == "")
    #expect(SettingsCopy.passwordsReady(PasswordsState(enabled: true)) == "")
    #expect(SettingsCopy.passwordsReady(PasswordsState(enabled: false, count: 4)) == "")
    #expect(SettingsCopy.passwordsReady(PasswordsState(enabled: true, needsPasscode: true, leftOnPhone: true)) == "Passwords are still on this iPhone. Remove them in Sync settings.")
    #expect(SettingsCopy.passwordsReady(PasswordsState(saveFailed: true)).contains("couldn’t save this setting, so filling is still off"))
    #expect(SettingsCopy.passwordsReady(PasswordsState(needsPasscode: true)) == "Set a passcode on this iPhone to fill passwords.")
    #expect(SettingsCopy.passwordsReady(PasswordsState(lockUnavailable: true)).contains("Face ID and your passcode can’t be checked right now"))
  }

  @Test func passwordsFootersAreBrief() {
    #expect(SettingsCopy.passwordsFillFooter == "Use your Mac’s passwords in regular Ardia tabs only. Requires Face ID or your passcode.")
    #expect(SettingsCopy.offerToSaveFooter(neverSaved: 0) == "Saved passwords sync to your Mac. No prompts in private tabs.")
    #expect(SettingsCopy.offerToSaveFooter(neverSaved: 1) == "Saved passwords sync to your Mac. No prompts in private tabs. 1 site is never offered.")
    #expect(SettingsCopy.offerToSaveFooter(neverSaved: 1200) == "Saved passwords sync to your Mac. No prompts in private tabs. 1,200 sites are never offered.")
  }

  @Test func filterCountsOnlyEnabledLists() {
    let lists = [
      FilterListRow(id: "a", title: "A", group: "Ads", isOn: true, rules: 1000),
      FilterListRow(id: "b", title: "B", group: "Ads", isOn: false, rules: 50),
      FilterListRow(id: "c", title: "C", group: "Privacy", isOn: true, rules: 1),
    ]
    #expect(SettingsCopy.filterSummary(lists) == "2 lists · 1,001 rules")
    #expect(SettingsCopy.filterSummary([lists[0]]) == "1 list · 1,000 rules")
    #expect(SettingsCopy.trustedValue([]) == "None")
    #expect(SettingsCopy.trustedValue(["a.com", "b.com"]) == "2")
    #expect(SettingsCopy.myFiltersValue("! comment\n||ads.example.com^\n\nexample.com##.x") == "2")
  }

  @Test func phraseFooterAndCounter() {
    #expect(SettingsCopy.phraseCounter(PhraseStatus(wordCount: 3)) == "3/24 words")
    #expect(SettingsCopy.phraseCounter(PhraseStatus(wordCount: 25)) == "too many words")
    #expect(SettingsCopy.phraseFooter(PhraseStatus(wordCount: 3)) == StatusLine(SettingsCopy.macHint))
    #expect(SettingsCopy.phraseFooter(PhraseStatus(wordCount: 24, isValid: true)).text == "All 24 words check out.")
    #expect(SettingsCopy.phraseFooter(PhraseStatus(wordCount: 5, unknownWordIndexes: [2])).isWarning)
  }

  @Test(arguments: ["https://example.com/list.txt", "", "http://example.com/x", "https://localhost/x", "ftp://a.b"])
  func addListNeedsHttpsWithADot(address: String) {
    let ok = address.isEmpty || address == "https://example.com/list.txt"
    #expect((SettingsCopy.addListProblem(address) == nil) == ok)
  }
}

@Suite struct DemoServicesTests {
  @Test func commandsUpdateDemoState() async {
    let services = DemoSettingsServices()
    _ = await services.run(.setList(id: "easylist", on: false))
    _ = await services.run(.untrust(host: "nytimes.com"))
    _ = await services.run(.revoke(host: "meet.google.com", kind: "camera"))
    #expect(services.filterLists.first { $0.id == "easylist" }?.isOn == false)
    #expect(services.trustedHosts == ["news.ycombinator.com"])
    #expect(services.sitePermissions.first?.kinds == ["microphone"])
    #expect(services.commands.count == 3)
  }

  @Test func phraseCheckCountsWords() {
    let services = DemoSettingsServices()
    #expect(services.checkPhrase("  alpha  beta ").wordCount == 2)
    #expect(services.checkPhrase(Array(repeating: "word", count: 24).joined(separator: " ")).isValid)
  }
}
