public import ArdiaMobile

public final class SyncClient: Sendable {
    public let session: SyncSession

    public init(session: SyncSession) {
        self.session = session
    }

    public var deviceId: String {
        session.deviceId()
    }

    public func cycle(
        _ local: LocalBrowsing,
        retiring: Bool = false,
        deadline: Duration? = nil
    ) async throws(CoreError) -> SyncCycle {
        let session = session
        let deadlineMs = deadline.map { UInt32(clamping: $0.components.seconds * 1000 + $0.components.attoseconds / 1_000_000_000_000_000) }
        do {
            return try await withTaskCancellationHandler {
                try await session.cycle(local: local, retiring: retiring, deadlineMs: deadlineMs)
            } onCancel: {
                session.cancel()
            }
        } catch {
            throw CoreError(folding: error)
        }
    }

    public func cachedSnapshot() async throws(CoreError) -> CachedSyncView {
        try await coreCall { try await session.cachedSnapshot() }
    }

    public func send(url: String, title: String, to device: String, profile: String, key: String) async throws(CoreError) {
        try await coreCall { try await session.send(url: url, title: title, toDevice: device, profileSyncId: profile, key: key) }
    }

    public func sendState(key: String, profileSyncId: String? = nil) async throws(CoreError) -> SendState {
        try await coreCall { try await session.sendState(key: key, profileSyncId: profileSyncId) }
    }

    public func acknowledge(_ tabs: [ReceivedTab]) async throws(CoreError) {
        try await coreCall { try await session.acknowledge(tabs: tabs) }
    }

    public func acknowledgeRemovals(_ removals: [HistoryRemoval]) async throws(CoreError) {
        try await coreCall { try await session.acknowledgeRemovals(removals: removals) }
    }

    public func addBookmark(url: String, title: String, profile: String) async throws(CoreError) -> Bool {
        try await coreCall { try await session.addBookmark(url: url, title: title, profileSyncId: profile) }
    }

    public func removeBookmark(key: String, profile: String) async throws(CoreError) {
        try await coreCall { try await session.removeBookmark(key: key, profileSyncId: profile) }
    }

    public func stop(_ local: LocalBrowsing) async throws(CoreError) -> Bool {
        try await coreCall { try await session.stop(local: local) }
    }

    public func forget() async throws(CoreError) {
        try await coreCall { try await session.forget() }
    }

    public func retire() async throws(CoreError) {
        try await coreCall { try await session.retire() }
    }
}

public struct StartedSync: Sendable {
    public let client: SyncClient
    public let cached: CachedSyncView
}

extension CoreClient {
    public func startSync(_ start: SyncStart, folder: any SyncFolder, store: any LocalStore) async throws(CoreError) -> StartedSync {
        let core = core
        let started = try await coreCall { try await core.startSync(start: start, folder: folder, store: store) }
        return StartedSync(client: SyncClient(session: started.session), cached: started.cached)
    }
}
