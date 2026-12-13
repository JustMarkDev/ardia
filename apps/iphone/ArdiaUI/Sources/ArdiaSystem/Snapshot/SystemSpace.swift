import Foundation

public nonisolated struct SystemSpace: Codable, Hashable, Identifiable, Sendable {
  public static let nameLimit = 64
  public static let iconLimit = 64

  public var id: String
  public var name: String
  public var color: String?
  public var icon: String?
  public var isDefault: Bool
  public var isSelected: Bool
  public var receivers: [String]

  public init(id: String, name: String, color: String? = nil, icon: String? = nil, isDefault: Bool = false, isSelected: Bool = false, receivers: [String] = []) {
    self.id = id
    self.name = name
    self.color = color
    self.icon = icon
    self.isDefault = isDefault
    self.isSelected = isSelected
    self.receivers = receivers
  }

  func sanitized(knownMacs: Set<String>) -> SystemSpace? {
    guard let id = SystemText.identifier(id) else { return nil }
    let name = LinkRules.label(name, limit: Self.nameLimit)
    let icon = icon.map { LinkRules.label($0, limit: Self.iconLimit) }.flatMap { $0.isEmpty ? nil : $0 }
    return SystemSpace(
      id: id,
      name: name.isEmpty ? String(localized: "Space") : name,
      color: color.flatMap(SystemText.color),
      icon: icon,
      isDefault: isDefault,
      isSelected: isSelected,
      receivers: SystemText.unique(receivers.filter(knownMacs.contains))
    )
  }
}
