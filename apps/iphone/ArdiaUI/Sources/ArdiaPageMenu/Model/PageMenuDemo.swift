import Foundation

nonisolated enum PageMenuDemo {
  static var isTestBuild: Bool {
    (Bundle.main.object(forInfoDictionaryKey: "ArdiaTestBuild") as? String)?.uppercased() == "YES"
  }

  static func argument(_ name: String) -> String? {
    guard isTestBuild else { return nil }
    let arguments = ProcessInfo.processInfo.arguments
    guard let index = arguments.firstIndex(of: "-" + name), arguments.index(after: index) < arguments.endIndex else { return nil }
    let value = arguments[arguments.index(after: index)]
    return value.count <= 32 ? value : nil
  }
}
