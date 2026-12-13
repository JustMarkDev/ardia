import Foundation

nonisolated public struct AppIcon: Hashable, Sendable, Identifiable {
  public enum Artwork: String, CaseIterable, Sendable {
    case standard = "default"
    case midnight, daylight, plum, ocean, mono, noir

    public var title: String {
      switch self {
      case .standard: String(localized: "Default")
      case .midnight: String(localized: "Midnight")
      case .daylight: String(localized: "Daylight")
      case .plum: String(localized: "Plum")
      case .ocean: String(localized: "Ocean")
      case .mono: String(localized: "Mono")
      case .noir: String(localized: "Noir")
      }
    }
  }

  public enum Style: String, CaseIterable, Sendable, Identifiable {
    case paint, minimal

    public var id: String { rawValue }

    public var title: String {
      switch self {
      case .paint: String(localized: "Paint")
      case .minimal: String(localized: "Minimal")
      }
    }
  }

  public var artwork: Artwork
  public var style: Style

  public init(_ artwork: Artwork, style: Style = .paint) {
    self.artwork = artwork
    self.style = style
  }

  public init(alternateName: String?) {
    guard let alternateName, alternateName.hasPrefix(Self.prefix) else {
      self = .standard
      return
    }
    let id = alternateName.dropFirst(Self.prefix.count)
    let minimal = id.hasSuffix(Self.minimalSuffix)
    let artwork = Artwork(rawValue: String(minimal ? id.dropLast(Self.minimalSuffix.count) : id))
    self = artwork.map { AppIcon($0, style: minimal ? .minimal : .paint) } ?? .standard
  }

  public static let standard = AppIcon(.standard)
  private static let prefix = "AppIcon-"
  private static let minimalSuffix = "-flat"

  public static func choices(in style: Style) -> [AppIcon] {
    Artwork.allCases.map { AppIcon($0, style: style) }
  }

  public var id: String { artwork.rawValue + (style == .minimal ? Self.minimalSuffix : "") }

  public var alternateName: String? { self == .standard ? nil : Self.prefix + id }

  public var previewName: String { "AppIconPreview-" + id }

  public var summary: String {
    style == .minimal ? String(localized: "\(artwork.title), \(Style.minimal.title)") : artwork.title
  }
}
