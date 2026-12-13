import SwiftUI

nonisolated public enum SearchAnchorID: String, CaseIterable, Sendable, Codable {
  case address = "searchStageAnchor"
  case barPlus = "searchStagePlus"
  case startPlus = "searchStageStartPlus"
  case deckPlus = "searchStageDeckPlus"

  public var faceID: String { rawValue + "Face" }
}

nonisolated public enum SearchAnchorShape: Hashable, Sendable {
  case circle
  case capsule
}

nonisolated public enum SearchAnchorGlyph: Hashable, Sendable {
  case symbol(String)
  case host(String)
  case none
}

nonisolated public protocol SearchAnchor: Sendable {
  var id: SearchAnchorID { get }
  var frame: CGRect { get }
  var shape: SearchAnchorShape { get }
  var glyph: SearchAnchorGlyph { get }
  var tint: RGBA? { get }
}

nonisolated public struct ResolvedSearchAnchor: SearchAnchor, Hashable {
  public let id: SearchAnchorID
  public let frame: CGRect
  public let shape: SearchAnchorShape
  public let glyph: SearchAnchorGlyph
  public let tint: RGBA?

  public init(id: SearchAnchorID, frame: CGRect, shape: SearchAnchorShape, glyph: SearchAnchorGlyph, tint: RGBA? = nil) {
    self.id = id
    self.frame = frame
    self.shape = shape
    self.glyph = glyph
    self.tint = tint
  }
}

nonisolated public struct SearchAnchorSource {
  public let id: SearchAnchorID
  public let bounds: Anchor<CGRect>
  public let shape: SearchAnchorShape
  public let glyph: SearchAnchorGlyph
  public let tint: RGBA?

  public func resolved(in proxy: GeometryProxy) -> ResolvedSearchAnchor {
    ResolvedSearchAnchor(id: id, frame: proxy[bounds], shape: shape, glyph: glyph, tint: tint)
  }
}

nonisolated public struct SearchAnchorPreferenceKey: PreferenceKey {
  public static var defaultValue: [SearchAnchorID: SearchAnchorSource] { [:] }

  public static func reduce(value: inout [SearchAnchorID: SearchAnchorSource], nextValue: () -> [SearchAnchorID: SearchAnchorSource]) {
    value.merge(nextValue()) { _, newer in newer }
  }
}

nonisolated extension EnvironmentValues {
  @Entry public var searchMorphNamespace: Namespace.ID?
}

extension View {
  public func searchAnchor(_ id: SearchAnchorID, shape: SearchAnchorShape, glyph: SearchAnchorGlyph, tint: RGBA? = nil) -> some View {
    anchorPreference(key: SearchAnchorPreferenceKey.self, value: .bounds) { bounds in
      [id: SearchAnchorSource(id: id, bounds: bounds, shape: shape, glyph: glyph, tint: tint)]
    }
  }
}
