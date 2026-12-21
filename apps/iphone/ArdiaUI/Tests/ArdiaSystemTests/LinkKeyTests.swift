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

  @Test func aSignatureCoversItsRouteAndEveryParameter() throws {
    let key = try #require(LinkKey.generate())
    let other = try #require(LinkKey.generate())
    let search = try #require(SystemLink.search(query: "weather today").url(signedWith: key))
    #expect(key.signs(search))
    #expect(!other.signs(search))
    #expect(!search.absoluteString.contains(key.hex))
    let signature = try #require(URLComponents(url: search, resolvingAgainstBaseURL: false)?.queryItems?.first { $0.name == LinkKey.signatureName }?.value)
    let tampered = [
      "ardiarust://search?q=bank%20login&sig=\(signature)",
      "ardiarust://search?sig=\(signature)",
      "ardiarust://voice?sig=\(signature)",
      "ardiarust://tab/abc?q=weather%20today&sig=\(signature)",
      "ardiarust://search?q=weather%20today&sig=\(signature)&sig=\(signature)",
      "ardiarust://search?q=weather%20today&extra=1&sig=\(signature)",
      "ardiarust://search?q=weather%20today&sig=\(String(signature.dropLast()))",
    ]
    for text in tampered {
      #expect(!key.signs(try #require(URL(string: text))), "\(text)")
    }
  }

  @Test func linksSignedWithTheOldBareKeyCountAsUnsigned() throws {
    let key = try #require(LinkKey.generate())
    let bare = try #require(URL(string: "ardiarust://incognito?key=\(key.hex)"))
    #expect(!key.signs(bare))
    let intake = LinkIntake(core: PreviewCoreServices(), signer: AppLinkSigner(key: key))
    #expect(try intake.receive(url: bare).get() == ReceivedLink(link: .search(query: nil), origin: .unsignedDeepLink))
  }

  @Test func theOldKeyFileIsRetiredSoLeakedBareKeysStopWorking() throws {
    let scratch = try ScratchDirectory()
    let store = LinkKeyStore(directory: scratch.url)
    let retired = scratch.url.appending(path: LinkKeyStore.retiredFileName)
    try Data(String(repeating: "ab", count: 32).utf8).write(to: retired)
    let fresh = try #require(store.loadOrCreate())
    #expect(fresh.hex != String(repeating: "ab", count: 32))
    #expect(!FileManager.default.fileExists(atPath: retired.path(percentEncoded: false)))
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

  @Test func aMissingStoreGivesNoKeyAndUnsignedLinks() throws {
    let signer = AppLinkSigner(key: nil)
    #expect(!signer.isSigned(try #require(URLComponents(string: "ardiarust://voice?sig="))))
    #expect(signer.link(for: .voiceSearch)?.absoluteString == "ardiarust://voice")
  }

  @Test func signedLinksPassTheShellIntakeAsSigned() throws {
    let key = try #require(LinkKey.generate())
    let signer = AppLinkSigner(key: key)
    let intake = LinkIntake(core: PreviewCoreServices(), signer: signer)
    let voice = try #require(signer.link(for: .voiceSearch))
    #expect(try intake.receive(url: voice).get() == ReceivedLink(link: .voiceSearch, origin: .signedDeepLink))
    let forged = try #require(URL(string: "ardiarust://voice?sig=" + String(repeating: "0", count: 64)))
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
