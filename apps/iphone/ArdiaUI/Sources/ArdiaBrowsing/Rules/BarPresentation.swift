import ArdiaWeb

nonisolated public enum BarPresentation: Hashable, Sendable {
  case expanded
  case folded
  case hidden
}

nonisolated public struct BarFoldInput: Hashable, Sendable {
  public var collapseEnabled = true
  public var scrollDirection: ScrollDirection = .up
  public var pillTapped = false
  public var findOpen = false
  public var fullscreen = false
  public var failed = false

  public init(
    collapseEnabled: Bool = true, scrollDirection: ScrollDirection = .up, pillTapped: Bool = false, findOpen: Bool = false,
    fullscreen: Bool = false, failed: Bool = false
  ) {
    self.collapseEnabled = collapseEnabled
    self.scrollDirection = scrollDirection
    self.pillTapped = pillTapped
    self.findOpen = findOpen
    self.fullscreen = fullscreen
    self.failed = failed
  }

  public var presentation: BarPresentation {
    if fullscreen || findOpen { return .hidden }
    guard collapseEnabled, !failed, !pillTapped else { return .expanded }
    return scrollDirection == .down ? .folded : .expanded
  }
}
