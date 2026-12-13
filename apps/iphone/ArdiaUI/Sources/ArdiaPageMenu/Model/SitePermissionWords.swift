import ArdiaShell
import Foundation

nonisolated public enum SitePermissionWords {
  public static func title(_ kind: SitePermissionKind) -> String {
    switch kind {
    case .camera: String(localized: "Camera")
    case .microphone: String(localized: "Microphone")
    case .location: String(localized: "Location")
    }
  }

  public static func systemImage(_ kind: SitePermissionKind) -> String {
    switch kind {
    case .camera: "camera"
    case .microphone: "mic"
    case .location: "location"
    }
  }
}
