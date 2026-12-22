import ArdiaShell
import Foundation

nonisolated public enum UserMessage {
  public static func text(for error: CoreError) -> String {
    switch error {
    case .storage(.full): String(localized: "Your iPhone is out of storage.")
    case .storage(.protectedDataUnavailable): String(localized: "Unlock your iPhone to continue.")
    case .storage(.newerSchema): String(localized: "This data is from a newer version of Ardia.")
    case .storage(.corrupt): String(localized: "Ardia couldn’t read its saved data.")
    case .storage(.busy), .storage(.io), .storage(.changeDropped), .closed, .internal: String(localized: "Ardia couldn’t save this change.")
    case .sync(.wrongPhrase): String(localized: "That recovery phrase doesn’t match your Mac.")
    case .sync(.folderUnreadable): String(localized: "Ardia can’t read the sync folder.")
    case .sync(.chainMissing): String(localized: "Your Mac hasn’t synced to this folder yet.")
    case .sync(.damaged): String(localized: "Sync data on this iPhone is damaged.")
    case .sync(.newerFormat): String(localized: "Update Ardia to keep syncing.")
    case .sync(.deadline): String(localized: "Sync took too long. It will try again soon.")
    case .sync(.notConnected): String(localized: "Sync isn’t available right now.")
    case .invalidInput, .tooLarge: String(localized: "Ardia can’t use that.")
    case .cancelled: String(localized: "Stopped.")
    }
  }
}
