import Foundation

nonisolated enum SettingsDemo {
  static var isTestBuild: Bool {
    (Bundle.main.object(forInfoDictionaryKey: "ArdiaTestBuild") as? String)?.uppercased() == "YES"
  }

  static func argument(_ name: String) -> String? {
    guard isTestBuild else { return nil }
    let arguments = ProcessInfo.processInfo.arguments
    guard let index = arguments.firstIndex(of: "-" + name), arguments.index(after: index) < arguments.endIndex else { return nil }
    let value = arguments[arguments.index(after: index)]
    return value.count <= 32 && value.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber) }) ? value : nil
  }
}
