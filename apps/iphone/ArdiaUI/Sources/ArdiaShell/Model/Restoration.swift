import Foundation

nonisolated public struct ShellRestoration: Codable, Hashable, Sendable {
  public static let currentVersion = 1
  public static let largestEncoding = 4 * 1024

  public var version: Int
  public var surface: Surface
  public var sheet: SheetRoute?
  public var onboardingStep: Int?

  public init(surface: Surface, sheet: SheetRoute?, onboardingStep: Int?) {
    version = Self.currentVersion
    self.surface = surface
    self.sheet = sheet?.isRestorable == true ? sheet : nil
    self.onboardingStep = onboardingStep.map { min(max($0, 0), 32) }
  }

  public func encoded() -> Data? {
    guard let data = try? JSONEncoder().encode(self), data.count <= Self.largestEncoding else { return nil }
    return data
  }

  public static func decode(_ data: Data?) -> ShellRestoration? {
    guard let data, data.count <= largestEncoding,
      let decoded = try? JSONDecoder().decode(ShellRestoration.self, from: data),
      decoded.version == currentVersion
    else { return nil }
    return ShellRestoration(surface: decoded.surface, sheet: decoded.sheet, onboardingStep: decoded.onboardingStep)
  }
}
