import Foundation

nonisolated public protocol SettingsChoice: RawRepresentable, CaseIterable, Hashable, Sendable, Identifiable where RawValue == String, AllCases == [Self] {
  var title: String { get }
}

nonisolated extension SettingsChoice {
  public var id: String { rawValue }
}

nonisolated public enum TabArchiveInterval: String, SettingsChoice {
  case oneHour, fourHours, twelveHours, day, threeDays, week, never

  public var title: String {
    switch self {
    case .oneHour: String(localized: "After 1 Hour")
    case .fourHours: String(localized: "After 4 Hours")
    case .twelveHours: String(localized: "After 12 Hours")
    case .day: String(localized: "After 1 Day")
    case .threeDays: String(localized: "After 3 Days")
    case .week: String(localized: "After 1 Week")
    case .never: String(localized: "Never")
    }
  }
}

nonisolated public enum NightShadeMode: String, SettingsChoice {
  case disabled, automatic, always

  public var title: String {
    switch self {
    case .disabled: String(localized: "Off")
    case .automatic: String(localized: "Auto")
    case .always: String(localized: "Always")
    }
  }
}

nonisolated public enum SwipeNavigation: String, SettingsChoice {
  case screenEdges, anywhere, disabled

  public var title: String {
    switch self {
    case .screenEdges: String(localized: "Edges")
    case .anywhere: String(localized: "Anywhere")
    case .disabled: String(localized: "Off")
    }
  }
}

nonisolated public enum AppLinks: String, SettingsChoice {
  case ardia, app

  public var title: String {
    switch self {
    case .ardia: String(localized: "Ardia")
    case .app: String(localized: "App")
    }
  }
}

nonisolated public enum BarTint: String, SettingsChoice {
  case bar, plus, none

  public var title: String {
    switch self {
    case .bar: String(localized: "Whole Bar")
    case .plus: String(localized: "New Tab Button")
    case .none: String(localized: "None")
    }
  }
}

nonisolated public enum InterfaceStyle: String, SettingsChoice {
  case glass, classic

  public var title: String {
    switch self {
    case .glass: String(localized: "Glass")
    case .classic: String(localized: "Classic")
    }
  }
}

nonisolated public enum SchemeChoice: String, SettingsChoice {
  case matchMac, system, light, dark

  public var title: String {
    switch self {
    case .matchMac: String(localized: "Match My Mac")
    case .system: String(localized: "System")
    case .light: String(localized: "Light")
    case .dark: String(localized: "Dark")
    }
  }

  public static func offered(syncs: Bool) -> [SchemeChoice] {
    syncs ? allCases : allCases.filter { $0 != .matchMac }
  }

  public static func shown(_ stored: SchemeChoice, syncs: Bool) -> SchemeChoice {
    offered(syncs: syncs).contains(stored) ? stored : .system
  }
}

nonisolated public enum ClarityChoice: String, SettingsChoice {
  case frosted, clear

  public var title: String {
    switch self {
    case .frosted: String(localized: "Frosted")
    case .clear: String(localized: "Clear")
    }
  }

  public init(stored: Double) {
    self = stored > 0.5 ? .clear : .frosted
  }

  public var stored: Double {
    switch self {
    case .frosted: 0
    case .clear: 1
    }
  }
}

nonisolated public enum SkipLength: Int, CaseIterable, Hashable, Sendable, Identifiable {
  case ten = 10
  case fifteen = 15
  case thirty = 30

  public var id: Int { rawValue }

  public var title: String {
    String(localized: "\(rawValue) Seconds")
  }
}

nonisolated public enum TabViewStyle: String, CaseIterable, Hashable, Sendable, Identifiable {
  case stack, grid

  public var id: String { rawValue }

  public var title: String {
    switch self {
    case .stack: String(localized: "Stack")
    case .grid: String(localized: "Grid")
    }
  }
}
