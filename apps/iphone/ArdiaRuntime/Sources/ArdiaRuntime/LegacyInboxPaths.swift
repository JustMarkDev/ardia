import Foundation

extension CorePaths {
  nonisolated var legacyPhoneInbox: URL {
    legacyExpoDatabase.deletingLastPathComponent().deletingLastPathComponent()
      .appending(path: "PhoneSync", directoryHint: .isDirectory).appending(path: "inbox.json")
  }

  nonisolated var inboxLedger: URL { sync.appending(path: "inbox-ledger.json") }
  nonisolated var legacySharesLedger: URL { sync.appending(path: "legacy-shares.json") }
}
