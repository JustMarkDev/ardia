import Foundation
import Testing
@testable import ArdiaSettings

@Suite("Custom filter lists")
struct CustomFilterListTests {
  @Test(arguments: [
    ("https://example.com/list.txt", true),
    ("  https://lists.example.org/a?b=c  ", true),
    ("http://example.com/list.txt", false),
    ("https://localhost/list.txt", false),
    ("https://user:pw@example.com/x", false),
    ("https://exa mple.com/x", false),
    ("javascript:alert(1)", false),
    ("file:///etc/hosts", false),
    ("https://.example.com/", false),
    ("", false),
  ])
  func validatesAddresses(text: String, ok: Bool) {
    let result = CustomFilterList.address(text)
    if case .success = result { #expect(ok) } else { #expect(!ok) }
  }

  @Test func refusesOverlongAddresses() {
    let result = CustomFilterList.address("https://example.com/" + String(repeating: "a", count: 3000))
    #expect(result == .failure(.invalidAddress))
  }

  @Test func idsAreStableAndSafeForTheCore() throws {
    let url = try CustomFilterList.address("https://example.com/list.txt").get()
    let id = CustomFilterList.id(for: url)
    #expect(id == CustomFilterList.id(for: url))
    #expect(id.hasPrefix("custom-") && id.count == 19)
    #expect(id.allSatisfy { $0.isLetter || $0.isNumber || $0 == "-" })
    #expect(CustomFilterList.isCustom(id))
  }

  @Test(arguments: [
    ("[Adblock Plus 2.0]\n! Title: Mine", true),
    ("||ads.example^\n", true),
    ("0.0.0.0 tracker.example\n", true),
    ("<!DOCTYPE html><html><body>Not found</body></html>", false),
    ("just some text\nwithout rules", false),
  ])
  func sniffsFilterLists(text: String, looksLike: Bool) {
    #expect(CustomFilterList.looksLikeFilterList(text) == looksLike)
  }

  @Test func titlesComeFromTheHeaderAndAreCleaned() throws {
    let url = try CustomFilterList.address("https://lists.example.com/a.txt").get()
    #expect(CustomFilterList.title(in: "! Title: My \u{202E}List\n||a^", fallback: url) == "My List")
    #expect(CustomFilterList.title(in: "||a^", fallback: url) == "lists.example.com")
    #expect(CustomFilterList.title(in: "! Title:    \n", fallback: url) == "lists.example.com")
  }

  @Test func capsDownloadedText() {
    #expect(CustomFilterList.text(from: Data(count: CustomFilterList.largestText + 1)) == nil)
    #expect(CustomFilterList.text(from: Data([0x7C, 0x7C, 0xE9])) == "||é")
  }

  @Test func mapsNetworkErrorsToWords() {
    #expect(CustomFilterList.refusal(for: URLError(.notConnectedToInternet)) == .offline)
    #expect(CustomFilterList.refusal(for: URLError(.timedOut)) == .timedOut)
    #expect(CustomFilterList.refusal(for: URLError(.cannotFindHost)) == .cannotFindHost)
    let tooLarge: any Error = FilterListRefusal.tooLarge
    #expect(CustomFilterList.refusal(for: tooLarge) == .tooLarge)
    #expect(CustomFilterList.refusal(for: URLError(.badServerResponse)) == .unreachable)
  }

  @Test func restoreMessageCountsListsThatWillBeRemoved() {
    #expect(!SettingsCopy.restoreListsMessage(customCount: 0).contains("removed"))
    #expect(SettingsCopy.restoreListsMessage(customCount: 1).contains("1 list you added"))
    #expect(SettingsCopy.restoreListsMessage(customCount: 3).contains("3 lists you added"))
  }

  @Test func demoAddsAndRemovesLists() async {
    let services = DemoSettingsServices()
    #expect(!(await services.run(.addList(url: "http://insecure.example/list"))))
    #expect(services.listRefusal == FilterListRefusal.invalidAddress.message)
    #expect(await services.run(.addList(url: "https://lists.example.com/a.txt")))
    let added = services.filterLists.filter(\.isCustom)
    #expect(added.count == 1)
    #expect(!(await services.run(.addList(url: "https://lists.example.com/a.txt"))))
    #expect(services.listRefusal == FilterListRefusal.alreadyAdded.message)
    #expect(await services.run(.removeList(id: added[0].id)))
    #expect(services.filterLists.allSatisfy { !$0.isCustom })
  }
}
