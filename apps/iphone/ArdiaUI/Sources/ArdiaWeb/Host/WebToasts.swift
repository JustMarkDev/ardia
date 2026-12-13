import ArdiaDesign
import ArdiaShell
import Foundation

extension Toast {
  static func noAppCanOpen() -> Toast {
    Toast(key: "no-app", title: String(localized: "No App Can Open This Link"), systemImage: "hand.raised", outcome: .warning)
  }
}
