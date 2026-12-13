import CoreGraphics

nonisolated public struct DisplayCorner: Hashable, Sendable {
  public let radius: CGFloat

  public init(radius: CGFloat) {
    self.radius = radius.isFinite ? max(radius, 0) : 0
  }

  public struct Row: Hashable, Sendable {
    public let short: Int
    public let long: Int
    public let radius: CGFloat
  }

  public static let table: [Row] = [
    Row(short: 375, long: 667, radius: 0),
    Row(short: 375, long: 812, radius: 39),
    Row(short: 414, long: 896, radius: 39),
    Row(short: 360, long: 780, radius: 44),
    Row(short: 390, long: 844, radius: 47.33),
    Row(short: 428, long: 926, radius: 53.33),
    Row(short: 393, long: 852, radius: 55),
    Row(short: 430, long: 932, radius: 55),
    Row(short: 402, long: 874, radius: 62),
    Row(short: 420, long: 912, radius: 62),
    Row(short: 440, long: 956, radius: 62),
  ]

  public static let iPhone17eRadius: CGFloat = 47.33
  public static let iPhone17eModels: Set<String> = ["iPhone17,5"]

  public static func lookup(screen size: CGSize) -> DisplayCorner? {
    guard size.width.isFinite, size.height.isFinite, size.width > 0, size.height > 0 else { return nil }
    let short = Int(min(size.width, size.height).rounded())
    let long = Int(max(size.width, size.height).rounded())
    return table.first { $0.short == short && $0.long == long }.map { DisplayCorner(radius: $0.radius) }
  }

  public static func resolve(screen size: CGSize, model: String?) -> DisplayCorner? {
    if let model, iPhone17eModels.contains(model) { return DisplayCorner(radius: iPhone17eRadius) }
    return lookup(screen: size)
  }
}
