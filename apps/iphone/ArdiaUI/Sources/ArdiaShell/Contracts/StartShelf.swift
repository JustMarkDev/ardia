import ArdiaDesign
import Foundation
import Observation
import SwiftUI

nonisolated public enum StartSection: String, Hashable, Sendable, Codable, CaseIterable, Identifiable {
  case readingList
  case bookmarks
  case history

  public var id: String { rawValue }

  public var title: String {
    switch self {
    case .readingList: String(localized: "Reading List")
    case .bookmarks: String(localized: "Bookmarks")
    case .history: String(localized: "Recent History")
    }
  }

  public var systemImage: String {
    switch self {
    case .readingList: "eyeglasses"
    case .bookmarks: "book"
    case .history: "clock"
    }
  }

  public var librarySection: LibrarySection {
    switch self {
    case .readingList: .readingList
    case .bookmarks: .bookmarks
    case .history: .history
    }
  }

  public var limit: Int {
    switch self {
    case .readingList, .bookmarks: 8
    case .history: 5
    }
  }
}

nonisolated public enum StartBackdrop: Hashable, Sendable, Codable {
  case space
  case preset(SpacePreset)

  public static let curatedPresets: [SpacePreset] = [.plum, .blue, .purple, .green, .orange, .neutral]
  public static let curated: [StartBackdrop] = [StartBackdrop.space] + curatedPresets.map { StartBackdrop.preset($0) }

  public func look(space: SpaceLook) -> SpaceLook {
    switch self {
    case .space: space
    case .preset(let preset): SpaceLook(preset: preset)
    }
  }

  public var title: String {
    switch self {
    case .space: String(localized: "Space")
    case .preset(let preset): preset.name
    }
  }
}

nonisolated public struct StartPreferences: Hashable, Sendable, Codable {
  public var shown: Set<StartSection>
  public var backdrop: StartBackdrop

  public init(shown: Set<StartSection> = [], backdrop: StartBackdrop = .space) {
    self.shown = shown
    self.backdrop = backdrop
  }

  enum CodingKeys: String, CodingKey {
    case shown
    case backdrop
  }

  public init(from decoder: any Decoder) throws {
    let container = try decoder.container(keyedBy: CodingKeys.self)
    shown = try container.decodeIfPresent(Set<StartSection>.self, forKey: .shown) ?? []
    backdrop = try container.decodeIfPresent(StartBackdrop.self, forKey: .backdrop) ?? .space
  }

  public static let standard = StartPreferences()

  public func shows(_ section: StartSection) -> Bool { shown.contains(section) }

  public mutating func set(_ section: StartSection, shown isShown: Bool) {
    if isShown { shown.insert(section) } else { shown.remove(section) }
  }

  public var shownSections: [StartSection] { StartSection.allCases.filter(shows) }

  public func visibleSections(incognito: Bool, searching: Bool) -> [StartSection] {
    incognito || searching ? [] : shownSections
  }
}

@Observable
public final class StartPreferencesStore {
  nonisolated public static let defaultsKey = "ardia.start.preferences"

  public private(set) var preferences: StartPreferences
  @ObservationIgnored private let defaults: UserDefaults

  public init(defaults: UserDefaults = .standard) {
    self.defaults = defaults
    preferences = defaults.data(forKey: Self.defaultsKey).flatMap { try? JSONDecoder().decode(StartPreferences.self, from: $0) } ?? .standard
  }

  public func set(_ section: StartSection, shown: Bool) {
    var next = preferences
    next.set(section, shown: shown)
    apply(next)
  }

  public func setBackdrop(_ backdrop: StartBackdrop) {
    var next = preferences
    next.backdrop = backdrop
    apply(next)
  }

  public func reset() {
    apply(.standard)
  }

  private func apply(_ next: StartPreferences) {
    guard next != preferences else { return }
    preferences = next
    guard let data = try? JSONEncoder().encode(next) else { return }
    defaults.set(data, forKey: Self.defaultsKey)
  }
}

nonisolated public struct StartShelfItem: Identifiable, Hashable, Sendable {
  public var id: String
  public var url: String
  public var title: String
  public var host: String
  public var date: Date?

  public init(id: String, url: String, title: String, host: String, date: Date? = nil) {
    self.id = id
    self.url = url
    self.title = title
    self.host = host
    self.date = date
  }

  public var displayTitle: String { title.isEmpty ? (host.isEmpty ? url : host) : title }
}

public nonisolated protocol StartShelfSource: AnyObject, Sendable {
  func items(for section: StartSection, limit: Int) async -> [StartShelfItem]
  func markRead(url: String) async
}

nonisolated extension EnvironmentValues {
  @Entry public var startShelf: (any StartShelfSource)?
  @Entry public var startPreferences: StartPreferencesStore?
}
