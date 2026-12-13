import ArdiaCoreKit

typealias MobileError = CoreError
typealias MobileUrlSource = UrlSource
typealias MobileValidatedUrl = ValidatedUrl
typealias MobileDisplayUrl = DisplayUrl
typealias MobileUrlKind = UrlKind
typealias MobileInvalidReason = InvalidReason
typealias MobileStorageCode = StorageCode
typealias MobileSyncCode = SyncCode
typealias MobileEvent = CoreEvent
typealias MobileOutboxReport = OutboxReport
typealias MobileDeviceKind = DeviceKind
typealias MobileSyncAttention = SyncAttention
typealias MobileDownloadState = DownloadState
typealias MobileTab = Tab
typealias MobileSpace = Space
typealias MobileBookmark = Bookmark
typealias MobileTransition = Transition
typealias MobileSettings = Settings

nonisolated func mobileValidate(_ text: String, _ source: MobileUrlSource) throws -> MobileValidatedUrl {
  try validateExternalUrl(text: text, source: source)
}

nonisolated func mobileDisplay(_ url: String) -> MobileDisplayUrl {
  displayUrl(url: url)
}

nonisolated func mobileRulesPrefix() -> String {
  contentRulesPrefix()
}

nonisolated func mobileCoreVersion() -> String {
  coreVersion()
}
