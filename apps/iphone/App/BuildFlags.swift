import Foundation

enum BuildFlags {
  static var isTestBuild: Bool {
    (Bundle.main.object(forInfoDictionaryKey: "ArdiaTestBuild") as? String)?.uppercased() == "YES"
  }

  static var defaultBrowserEntitled: Bool {
    (Bundle.main.object(forInfoDictionaryKey: "ArdiaDefaultBrowser") as? String)?.uppercased() == "YES"
  }
}
