#if os(iOS)
  import AppIntents
  import Foundation

  public struct CancelDownloadIntent: LiveActivityIntent {
    public static let title: LocalizedStringResource = "Cancel Download"
    public static let isDiscoverable = false

    @Parameter(title: "Download")
    public var downloadID: String

    public init() {}

    public init(downloadID: String) {
      self.downloadID = downloadID
    }

    @MainActor
    public func perform() async throws -> some IntentResult {
      if let id = IntentInput.downloadID(downloadID) {
        SystemLinkCenter.shared.cancelDownload(id)
      }
      return .result()
    }
  }
#endif
