import Foundation

nonisolated public enum AppVersionLabel {
  public static let testFlightReceiptName = "sandboxReceipt"

  public static func text(releaseVersion: String, build: String, isDebug: Bool, receiptName: String?) -> String {
    guard !isDebug, let release = ReleaseVersion(releaseVersion) else {
      return String(localized: "Ardia Dev (\(build))")
    }
    guard receiptName == testFlightReceiptName else {
      return String(localized: "Ardia \(release.appleVersion) (\(build))")
    }
    if let nightly = release.nightly {
      return String(localized: "Ardia \(release.appleVersion) Nightly \(nightly) (\(build))")
    }
    return String(localized: "Ardia \(release.appleVersion) Nightly (\(build))")
  }

  public static func receiptName(inHomeDirectory home: URL = .homeDirectory, fileManager: FileManager = .default) -> String? {
    let storeKit = home.appending(path: "StoreKit", directoryHint: .isDirectory)
    if fileManager.fileExists(atPath: storeKit.appending(path: testFlightReceiptName).path(percentEncoded: false)) {
      return testFlightReceiptName
    }
    if fileManager.fileExists(atPath: storeKit.appending(path: "receipt").path(percentEncoded: false)) {
      return "receipt"
    }
    return nil
  }

  public static func current(bundle: Bundle = .main, homeDirectory: URL = .homeDirectory, isDebug: Bool? = nil) -> String {
    let info = bundle.infoDictionary
    let releaseVersion = info?["ArdiaReleaseVersion"] as? String ?? ""
    let build = info?["CFBundleVersion"] as? String ?? "0"
    let testBuild = (info?["ArdiaTestBuild"] as? String)?.uppercased() == "YES"
    let debug: Bool
    if let isDebug {
      debug = isDebug
    } else {
      #if DEBUG
        debug = true
      #else
        debug = testBuild
      #endif
    }
    return text(
      releaseVersion: releaseVersion,
      build: build,
      isDebug: debug,
      receiptName: receiptName(inHomeDirectory: homeDirectory))
  }
}

nonisolated struct ReleaseVersion {
  let appleVersion: String
  let nightly: Int?

  init?(_ text: String) {
    guard let match = text.wholeMatch(of: /(\d+\.\d+\.\d+)(?:-nightly\.(\d+))?/) else { return nil }
    appleVersion = String(match.1)
    if let number = match.2 {
      guard let value = Int(number) else { return nil }
      nightly = value
    } else {
      nightly = nil
    }
  }
}
