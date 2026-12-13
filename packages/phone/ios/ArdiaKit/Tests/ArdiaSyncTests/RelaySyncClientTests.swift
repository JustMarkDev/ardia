import Foundation
import Testing
@testable import ArdiaSync

struct RelaySyncClientTests {
  @Test func rejectsPlainHttpOutsideLoopback() {
    #expect(RelaySyncClient.isAllowedURL("https://sync.ardia.dev"))
    #expect(RelaySyncClient.isAllowedURL("http://127.0.0.1:4321"))
    #expect(RelaySyncClient.isAllowedURL("http://localhost:4321"))
    #expect(!RelaySyncClient.isAllowedURL("http://sync.ardia.dev"))
    #expect(!RelaySyncClient.isAllowedURL("http://192.168.1.5:4321"))
    #expect(!RelaySyncClient.isAllowedURL("http://127.0.0.1:@example.com"))
    #expect(!RelaySyncClient.isAllowedURL("http://localhost:80@relay.example"))
    #expect(!RelaySyncClient.isAllowedURL("http://localhost.example:4321"))
    #expect(!RelaySyncClient.isAllowedURL("https://?x"))
    #expect(!RelaySyncClient.isAllowedURL("https://user@sync.ardia.dev"))
  }

  @Test func sha256AndBase64UrlMatchWireFormat() {
    #expect(RelaySyncClient.sha256Hex(Data()) == "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
    #expect(RelaySyncClient.base64URL(Data([0xfb, 0xff, 0xfe])) == "-__-")
  }
}
