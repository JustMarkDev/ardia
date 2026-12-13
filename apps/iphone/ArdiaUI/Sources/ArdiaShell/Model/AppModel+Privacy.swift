import SwiftUI

extension AppModel {
  public var isShowingPrivate: Bool {
    if shell.search?.incognito == true { return true }
    switch shell.surface {
    case .browsing: return selectedTab?.isPrivate == true
    case .deck: return isIncognito || selectedTab?.isPrivate == true
    case .start: return isIncognito
    }
  }

  public func hidesPrivateContent(in phase: ScenePhase) -> Bool {
    phase != .active && isShowingPrivate
  }
}
