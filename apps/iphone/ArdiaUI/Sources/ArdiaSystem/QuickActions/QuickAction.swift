import Foundation

public nonisolated enum QuickAction: String, CaseIterable, Hashable, Sendable {
  case newTab = "com.shivamhwp.ardiarust.search"
  case voiceSearch = "com.shivamhwp.ardiarust.voice"
  case incognito = "com.shivamhwp.ardiarust.incognito"

  public var title: LocalizedStringResource {
    switch self {
    case .newTab: "New Tab"
    case .voiceSearch: "Voice Search"
    case .incognito: "New Incognito Tab"
    }
  }

  public var symbol: String {
    switch self {
    case .newTab: "plus"
    case .voiceSearch: "mic"
    case .incognito: "eyes"
    }
  }

  public var request: SystemRequest {
    switch self {
    case .newTab: .search(query: nil)
    case .voiceSearch: .voiceSearch
    case .incognito: .incognito
    }
  }

  public static func dynamic(voiceAvailable: Bool) -> [QuickAction] {
    voiceAvailable ? [.voiceSearch] : []
  }

  public init?(type: String) {
    self.init(rawValue: type)
  }
}
