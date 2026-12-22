public import ArdiaMobile
public import Foundation

public final class CoreClient: Sendable {
    public let core: Core
    public let tabs: Tabs
    public let history: History
    public let bookmarks: Bookmarks
    public let downloads: Downloads
    public let settings: Settings
    public let omnibox: Omnibox
    public let clearOnExit: ClearOnExit

    public init(core: Core) {
        self.core = core
        tabs = core.tabs()
        history = core.history()
        bookmarks = core.bookmarks()
        downloads = core.downloads()
        settings = core.settings()
        omnibox = core.omnibox()
        clearOnExit = core.clearOnExit()
    }

    public static func open(_ config: CoreConfig) async throws(CoreError) -> CoreClient {
        let core = try await coreCall { try await Core.open(config: config) }
        return CoreClient(core: core)
    }

    public static func setAsideAndReopen(_ config: CoreConfig) async throws(CoreError) -> CoreClient {
        let core = try await coreCall { try await Core.setAsideAndReopen(config: config) }
        return CoreClient(core: core)
    }

    public func events() -> CoreEvents {
        CoreEvents(stream: core.events())
    }

    public func apply(_ action: TabAction, at date: Date = .now) throws(CoreError) -> TabsChange {
        try coreCall { try tabs.apply(action: action, nowMs: date.unixMilliseconds) }
    }

    public func suggestWarm(_ query: String, options: SuggestOptions) -> SuggestResult? {
        omnibox.suggestWarm(query: query, options: options)
    }

    public func suggest(_ query: String, options: SuggestOptions) async throws(CoreError) -> SuggestResult {
        if Task.isCancelled {
            throw CoreError.Cancelled
        }
        if let warm = omnibox.suggestWarm(query: query, options: options) {
            return warm
        }
        let omnibox = omnibox
        return try await withCoreCancellation { token in
            try await omnibox.suggest(query: query, options: options, cancel: token)
        }
    }

    public func historyPage(before: VisitCursor?, query: String, limit: UInt32) async throws(CoreError) -> [Visit] {
        let history = history
        return try await withCoreCancellation { token in
            try await history.page(before: before, query: query, limit: limit, cancel: token)
        }
    }

    public func historySummary(limit: UInt32) async throws(CoreError) -> [HistoryRow] {
        let history = history
        return try await withCoreCancellation { token in
            try await history.summary(limit: limit, cancel: token)
        }
    }

    public func searchBookmarks(_ query: String, limit: UInt32) async throws(CoreError) -> [Bookmark] {
        let bookmarks = bookmarks
        return try await withCoreCancellation { token in
            try await bookmarks.search(query: query, limit: limit, cancel: token)
        }
    }

    public func ingestOutbox() async throws(CoreError) -> OutboxReport {
        try await coreCall { try await core.ingestOutbox() }
    }

    public func importLegacy() async throws(CoreError) -> LegacyImport {
        try await coreCall { try await core.importLegacy() }
    }

    public func checkpoint() async throws(CoreError) {
        try await coreCall { try await core.checkpoint() }
    }

    public func close() async throws(CoreError) {
        try await coreCall { try await core.close() }
    }
}

extension Date {
    public var unixMilliseconds: Int64 {
        Int64((timeIntervalSince1970 * 1000).rounded(.down))
    }

    public init(unixMilliseconds: Int64) {
        self.init(timeIntervalSince1970: Double(unixMilliseconds) / 1000)
    }
}

extension ValidatedUrl {
    public var foundationURL: URL? {
        URL(string: url)
    }
}

extension CoreConfig {
    public static func standard(
        dataDirectory: URL,
        appGroupDirectory: URL?,
        legacyExpoDatabase: URL?,
        checkIntegrity: Bool = false
    ) -> CoreConfig {
        CoreConfig(
            dataDir: dataDirectory.path(percentEncoded: false),
            appGroupDir: appGroupDirectory?.path(percentEncoded: false),
            legacyExpoDb: legacyExpoDatabase?.path(percentEncoded: false),
            workerThreads: 2,
            checkIntegrity: checkIntegrity
        )
    }
}
