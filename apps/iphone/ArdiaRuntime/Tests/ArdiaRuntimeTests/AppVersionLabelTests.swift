import Foundation
import Testing
@testable import ArdiaRuntime

@Suite("App version label")
struct AppVersionLabelTests {
  let testFlight = AppVersionLabel.testFlightReceiptName

  @Test("Debug builds always show Ardia Dev")
  func debugBuilds() {
    #expect(AppVersionLabel.text(releaseVersion: "1.0.1", build: "24", isDebug: true, receiptName: nil) == "Ardia Dev (24)")
    #expect(AppVersionLabel.text(releaseVersion: "0.2.47-nightly.2", build: "12", isDebug: true, receiptName: testFlight) == "Ardia Dev (12)")
  }

  @Test("Missing or malformed release versions fall back to Ardia Dev")
  func malformedVersions() {
    #expect(AppVersionLabel.text(releaseVersion: "", build: "3", isDebug: false, receiptName: "receipt") == "Ardia Dev (3)")
    #expect(AppVersionLabel.text(releaseVersion: "", build: "3", isDebug: false, receiptName: testFlight) == "Ardia Dev (3)")
    #expect(AppVersionLabel.text(releaseVersion: "1.0", build: "3", isDebug: false, receiptName: testFlight) == "Ardia Dev (3)")
    #expect(AppVersionLabel.text(releaseVersion: "0.2.47-beta.1", build: "3", isDebug: false, receiptName: testFlight) == "Ardia Dev (3)")
  }

  @Test("TestFlight receipts label builds as Nightly")
  func testFlightBuilds() {
    #expect(AppVersionLabel.text(releaseVersion: "0.2.47-nightly.2", build: "40", isDebug: false, receiptName: testFlight) == "Ardia 0.2.47 Nightly 2 (40)")
    #expect(AppVersionLabel.text(releaseVersion: "1.0.1", build: "24", isDebug: false, receiptName: testFlight) == "Ardia 1.0.1 Nightly (24)")
  }

  @Test("App Store and unsigned release builds show the release version")
  func releaseBuilds() {
    #expect(AppVersionLabel.text(releaseVersion: "1.0.1", build: "24", isDebug: false, receiptName: "receipt") == "Ardia 1.0.1 (24)")
    #expect(AppVersionLabel.text(releaseVersion: "0.2.47-nightly.2", build: "40", isDebug: false, receiptName: "receipt") == "Ardia 0.2.47 (40)")
    #expect(AppVersionLabel.text(releaseVersion: "1.0.1", build: "24", isDebug: false, receiptName: nil) == "Ardia 1.0.1 (24)")
  }

  @Test("Receipt detection distinguishes TestFlight, App Store, and missing receipts")
  func receiptDetection() throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    #expect(AppVersionLabel.receiptName(inHomeDirectory: scratch.root) == nil)
    let storeKit = scratch.root.appending(path: "StoreKit", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: storeKit, withIntermediateDirectories: true)
    try Data().write(to: storeKit.appending(path: "receipt"))
    #expect(AppVersionLabel.receiptName(inHomeDirectory: scratch.root) == "receipt")
    try Data().write(to: storeKit.appending(path: testFlight))
    #expect(AppVersionLabel.receiptName(inHomeDirectory: scratch.root) == testFlight)
  }
}
