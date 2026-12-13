import ArdiaIntegration
import ArdiaShell
import ArdiaSystem
import Foundation
import Testing

struct LinkKeyTests {
  @Test func generatedKeysAreSixtyFourLowercaseHexAndDistinct() throws {
    let first = try #require(LinkKey.generate())
    let second = try #require(LinkKey.generate())
    #expect(first.hex.utf8.count == 64)
    #expect(first.hex.allSatisfy { $0.isHexDigit && !$0.isUppercase })
    #expect(first != second)
  }

  @Test(arguments: ["", "abc", String(repeating: "g", count: 64), String(repeating: "a", count: 63), String(repeating: "a", count: 65), String(repeating: "é", count: 32)])
  func malformedKeysAreRejected(hex: String) {
    #expect(LinkKey(hex: hex) == nil)
  }

  @Test func matchingIsExact() throws {
    let key = try #require(LinkKey(hex: String(repeating: "ab", count: 32)))
    #expect(key.matches(String(repeating: "ab", count: 32)))
    #expect(key.matches(String(repeating: "AB", count: 32)))
    #expect(!key.matches(String(repeating: "ab", count: 31) + "ac"))
    #expect(!key.matches(String(repeating: "ab", count: 31)))
    #expect(!key.matches(""))
  }

  @Test func signedURLsCarryExactlyOneKey() throws {
    let key = try #require(LinkKey.generate())
    let signed = try #require(SystemLink.voiceSearch.url(signedWith: key))
    #expect(key.signs(signed))
    let doubled = try #require(URL(string: signed.absoluteString + "&key=\(key.hex)"))
    #expect(!key.signs(doubled))
    let unsigned = try #require(SystemLink.voiceSearch.url())
    #expect(!key.signs(unsigned))
  }

  @Test func theStoreCreatesOnceAndReloadsTheSameKey() throws {
    let scratch = try ScratchDirectory()
    let store = LinkKeyStore(directory: scratch.url.appending(path: "System"))
    let created = try #require(store.loadOrCreate())
    #expect(store.load() == created)
    #expect(store.loadOrCreate() == created)
    let names = try FileManager.default.contentsOfDirectory(atPath: store.directory.path(percentEncoded: false))
    #expect(names == [LinkKeyStore.fileName])
  }

  @Test(arguments: [Data("short".utf8), Data(String(repeating: "z", count: 64).utf8), Data(repeating: 0x61, count: 4096), Data()])
  func malformedFilesAreReplaced(contents: Data) throws {
    let scratch = try ScratchDirectory()
    let store = LinkKeyStore(directory: scratch.url)
    try contents.write(to: store.file)
    #expect(store.load() == nil)
    let fresh = try #require(store.loadOrCreate())
    #expect(store.load() == fresh)
  }

  @Test func racingCreatorsAgreeOnOneKey() async throws {
    let scratch = try ScratchDirectory()
    let directory = scratch.url
    let keys = await withTaskGroup(of: LinkKey?.self) { group in
      for _ in 0..<32 {
        group.addTask { @concurrent in LinkKeyStore(directory: directory).loadOrCreate() }
      }
      var collected: [LinkKey?] = []
      for await key in group { collected.append(key) }
      return collected
    }
    let unique = Set(keys.compactMap(\.self))
    #expect(keys.count == 32)
    #expect(unique.count == 1)
    #expect(LinkKeyStore(directory: directory).load() == unique.first)
  }

  @Test func aMissingStoreGivesNoKeyAndUnsignedLinks() {
    let signer = AppLinkSigner(key: nil)
    #expect(!signer.isSigned(key: ""))
    #expect(signer.link(for: .voiceSearch)?.absoluteString == "ardiarust://voice")
  }

  @Test func signedLinksPassTheShellIntakeAsSigned() throws {
    let key = try #require(LinkKey.generate())
    let signer = AppLinkSigner(key: key)
    let intake = LinkIntake(core: PreviewCoreServices(), signer: signer)
    let voice = try #require(signer.link(for: .voiceSearch))
    #expect(try intake.receive(url: voice).get() == ReceivedLink(link: .voiceSearch, origin: .signedDeepLink))
    let forged = try #require(URL(string: "ardiarust://voice?key=" + String(repeating: "0", count: 64)))
    #expect(try intake.receive(url: forged).get() == ReceivedLink(link: .search(query: nil), origin: .unsignedDeepLink))
  }

  @Test func openLinksStayUnsignedSoTheyCountAsFromAnotherApp() throws {
    let signer = AppLinkSigner(key: LinkKey.generate())
    let intake = LinkIntake(core: PreviewCoreServices(), signer: signer)
    let url = try #require(signer.link(for: .open(url: "https://example.com/a?b=1&c=2#frag")))
    let received = try intake.receive(url: url).get()
    #expect(received.origin == .unsignedDeepLink)
    guard case .open(let validated) = received.link else {
      Issue.record("expected open")
      return
    }
    #expect(validated.url == "https://example.com/a?b=1&c=2#frag")
    #expect(validated.fromAnotherApp)
  }

  @Test func anExistingKeyThatCantBeReadIsNeverReplaced() throws {
    let scratch = try ScratchDirectory()
    let store = LinkKeyStore(directory: scratch.url.appending(path: "System"))
    let original = try #require(store.loadOrCreate())
    let path = store.file.path(percentEncoded: false)
    try FileManager.default.setAttributes([.posixPermissions: 0o000], ofItemAtPath: path)
    #expect(store.loadOrCreate { LinkKey.generate() } == nil)
    try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: path)
    #expect(store.load() == original)
    let names = try FileManager.default.contentsOfDirectory(atPath: store.directory.path(percentEncoded: false))
    #expect(names == [LinkKeyStore.fileName])
  }
}
