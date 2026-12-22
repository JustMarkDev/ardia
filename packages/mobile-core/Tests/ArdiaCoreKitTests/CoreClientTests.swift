import ArdiaCoreKit
import Foundation
import Testing

private func scratchDirectory() throws -> URL {
    let url = FileManager.default.temporaryDirectory.appending(path: "ardia-core-tests-\(UUID().uuidString)", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
    return url
}

private func openClient(appGroup: URL? = nil) async throws -> (CoreClient, URL) {
    let directory = try scratchDirectory()
    let config = CoreConfig.standard(
        dataDirectory: directory.appending(path: "Core", directoryHint: .isDirectory),
        appGroupDirectory: appGroup,
        legacyExpoDatabase: nil,
        checkIntegrity: true
    )
    return (try await CoreClient.open(config), directory)
}

@Suite("Core client")
struct CoreClientTests {
    @Test("Opening a tab selects it and announces the change")
    func openingATab() async throws {
        let (client, directory) = try await openClient()
        defer { try? FileManager.default.removeItem(at: directory) }
        var events = client.events().makeAsyncIterator()
        let change = try client.apply(.open(request: OpenRequest(
            url: "https://example.com/",
            title: nil,
            origin: .typed,
            isPrivate: false,
            after: nil,
            selecting: true,
            spaceId: nil,
            received: nil,
            pinnedKey: nil
        )))
        let opened = try #require(change.opened)
        #expect(change.selectedId == opened.id)
        #expect(client.tabs.snapshot().open.map(\.url) == ["https://example.com/"])
        #expect(await events.next() == .tabsChanged(revision: change.revision, change: nil))
        try await client.close()
        #expect(await events.next() == nil)
    }

    @Test("Text passed to the core is always valid Unicode")
    func validUnicode() {
        let units: [unichar] = [0x61, 0xD83D, 0x62, 0xDE00]
        let title = NSString(characters: units, length: units.count) as String
        #expect(cleanTitle(title: title) == "a\u{FFFD}b\u{FFFD}")
    }

    @Test("A cancelled task stops a core search")
    func cancellation() async throws {
        let (client, directory) = try await openClient()
        defer { try? FileManager.default.removeItem(at: directory) }
        let search = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            return try await client.historyPage(before: nil, query: "", limit: 10)
        }
        await #expect(throws: CoreError.Cancelled) {
            try await search.value
        }
        try await client.close()
    }

    @Test("Iterating events ends when the task is cancelled")
    func eventCancellation() async throws {
        let (client, directory) = try await openClient()
        defer { try? FileManager.default.removeItem(at: directory) }
        let listener = Task {
            var count = 0
            for await _ in client.events() {
                count += 1
            }
            return count
        }
        listener.cancel()
        #expect(await listener.value == 0)
        try await client.close()
    }

    @Test("Shared pages arrive through the outbox once", .timeLimit(.minutes(1)))
    func outbox() async throws {
        let group = try scratchDirectory()
        defer { try? FileManager.default.removeItem(at: group) }
        _ = try outboxEnqueue(
            appGroupDir: group.path(percentEncoded: false),
            action: .addTab(url: "https://shared.example/", title: "Shared", spaceId: nil),
            nowMs: Date.now.unixMilliseconds
        )
        #expect(throws: CoreError.self) {
            try outboxEnqueue(appGroupDir: group.path(percentEncoded: false), action: .open(url: "javascript:alert(1)"), nowMs: Date.now.unixMilliseconds)
        }
        let (client, directory) = try await openClient(appGroup: group)
        defer { try? FileManager.default.removeItem(at: directory) }
        #expect(try await client.ingestOutbox().applied == 1)
        #expect(try await client.ingestOutbox().applied == 0)
        #expect(client.tabs.snapshot().open.count == 1)
        try await client.close()
    }

    @Test("Omnibox suggestWarm returns the same suggestions as suggest once warm")
    func omniboxSuggestWarm() async throws {
        let (client, directory) = try await openClient()
        defer { try? FileManager.default.removeItem(at: directory) }
        let now = Date.now.unixMilliseconds
        let opened = try #require(try client.apply(.open(request: OpenRequest(
            url: "https://swift.org/",
            title: "Swift",
            origin: .typed,
            isPrivate: false,
            after: nil,
            selecting: true,
            spaceId: nil,
            received: nil,
            pinnedKey: nil
        ))).opened)
        _ = try await client.tabs.commitNavigation(commit: NavigationCommit(
            tabId: opened.id,
            navigationId: 1,
            url: "https://swift.org/",
            title: "Swift",
            faviconUrl: nil,
            transition: .typed,
            canGoBack: false,
            canGoForward: false,
            committedMs: now
        ))
        try await client.close()
        let reopened = try await CoreClient.open(CoreConfig.standard(
            dataDirectory: directory.appending(path: "Core", directoryHint: .isDirectory),
            appGroupDirectory: nil,
            legacyExpoDatabase: nil,
            checkIntegrity: true
        ))
        let options = SuggestOptions(
            limit: 8,
            nowMs: now,
            currentTabId: nil,
            currentUrl: nil,
            preventInline: false,
            remote: RemoteSuggestions(queries: [], sites: [])
        )
        let result = try await reopened.suggest("swif", options: options)
        #expect(result.items.contains { if case .page(_, let url, _, _, _, _, _) = $0 { url == "https://swift.org/" } else { false } })
        let warm = try #require(reopened.suggestWarm("swif", options: options))
        #expect(warm == result)
        #expect(try await reopened.suggest("swif", options: options) == result)
        try await reopened.close()
        #expect(reopened.suggestWarm("swif", options: options) == nil)
    }
}

@Suite("Free functions")
struct FreeFunctionTests {
    @Test("Every blocked scheme is refused from every source", arguments: ["javascript:alert(1)", "data:text/html,x", "blob:https://a.example/x", "file:///etc/passwd"])
    func blockedSchemes(text: String) {
        for source in [UrlSource.typed, .pasted, .deepLinkUnsigned, .shareExtension, .intent] {
            #expect(throws: CoreError.InvalidInput(field: "url", reason: .blockedScheme)) {
                try validateExternalUrl(text: text, source: source)
            }
        }
    }

    @Test("A web address from another app validates and builds a URL")
    func webAddress() throws {
        let validated = try validateExternalUrl(text: "https://example.com/a?b=c", source: .shareExtension)
        #expect(validated.fromAnotherApp)
        #expect(validated.foundationURL?.host() == "example.com")
    }

    @Test("Lookalike hosts are flagged for display")
    func lookalike() {
        #expect(displayUrl(url: "https://xn--80ak6aa92e.com/").hostIsLookalike)
    }

    @Test("Milliseconds round trip through Date")
    func milliseconds() {
        let date = Date(unixMilliseconds: 1_700_000_000_123)
        #expect(date.unixMilliseconds == 1_700_000_000_123)
    }
}

@Suite("Sync")
struct SyncTests {
    @Test("A recovery phrase round trips and a wrong one is named")
    func phrase() throws {
        let entropy = try syncGenerateEntropy()
        let phrase = try syncPhraseOf(entropy: entropy)
        #expect(phrase.split(separator: " ").count == 24)
        #expect(try syncEntropyOf(phrase: phrase.uppercased()) == entropy)
        #expect(throws: CoreError.Sync(code: .wrongPhrase)) {
            try syncEntropyOf(phrase: "not a phrase")
        }
    }

    @Test("An empty folder has no sync data and a session cycles offline from it")
    func emptyFolder() async throws {
        let (client, directory) = try await openClient()
        defer { try? FileManager.default.removeItem(at: directory) }
        let shared = directory.appending(path: "Shared", directoryHint: .isDirectory)
        let local = directory.appending(path: "Local", directoryHint: .isDirectory)
        for url in [shared, local] {
            try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        }
        let entropy = try syncGenerateEntropy()
        let folder = try syncFolderAt(directory: shared.path(percentEncoded: false))
        let store = try syncStoreAt(directory: local.path(percentEncoded: false))
        #expect(syncCheckFolder(secret: entropy, folder: folder) == .noSyncData)
        let device = try syncNewDeviceId()
        try syncPrepareFresh(store: store, deviceId: device, ghosts: [])
        let started = try await client.startSync(
            SyncStart(deviceId: device, secret: entropy, folderIdentity: "file:///shared/", chainSeen: false),
            folder: folder,
            store: store
        )
        #expect(started.cached == .missing)
        let sync = started.client
        let cycle = try await sync.cycle(LocalBrowsing(deviceName: "iPhone", tabs: nil, visits: nil, fetchedDue: []))
        #expect(cycle.status != .ok)
        #expect(cycle.received.isEmpty)
        try await sync.retire()
        try await client.close()
    }
}
