import Darwin
import Foundation
import Synchronization
import Testing
import UniformTypeIdentifiers

@testable import ArdiaDesign

private func shareEvent<Value: Sendable>(
  _ event: String,
  from stream: (stream: AsyncStream<Value>, continuation: AsyncStream<Value>.Continuation),
  onTimeout: @escaping @Sendable () -> Void
) async throws -> Value {
  let watchdog = Task {
    do { try await Task.sleep(for: .seconds(5)) } catch { return }
    Issue.record("Timed out waiting for \(event)")
    onTimeout()
    stream.continuation.finish()
  }
  defer { watchdog.cancel() }
  var events = stream.stream.makeAsyncIterator()
  return try #require(await events.next(), "Expected \(event)")
}

private final class BlockingPropertyListProvider: NSItemProvider {
  let gate: DispatchSemaphore
  let entry: AsyncStream<Void>.Continuation

  init(gate: DispatchSemaphore, entry: AsyncStream<Void>.Continuation) {
    self.gate = gate
    self.entry = entry
    super.init()
  }

  override func loadItem(forTypeIdentifier typeIdentifier: String, options: [AnyHashable: Any]?, completionHandler: NSItemProvider.CompletionHandler?) {
    entry.yield(())
    entry.finish()
    gate.wait()
  }
}

struct ShareInputTests {
  private func provider(url: String) -> NSItemProvider {
    NSItemProvider(object: URL(string: url)! as NSURL)
  }

  private func provider(text: String) -> NSItemProvider {
    NSItemProvider(object: text as NSString)
  }

  private func provider(page url: String, title: String) -> NSItemProvider {
    let results: NSDictionary = [ShareInput.preprocessingKey: ["url": url, "title": title]]
    return NSItemProvider(item: results, typeIdentifier: UTType.propertyList.identifier)
  }

  @Test func `Safari's page and URL become one page with its title`() async {
    let request = ShareInput.Request(
      providers: [provider(url: "https://en.wikipedia.org/wiki/Lisbon"), provider(page: "https://en.wikipedia.org/wiki/Lisbon", title: "Lisbon - Wikipedia")],
      contextTitle: ""
    )
    let item = await ShareInput.read(request)
    #expect(item == SharedItem(content: .page(URL(string: "https://en.wikipedia.org/wiki/Lisbon")!), title: "Lisbon - Wikipedia"))
    #expect(item.host == "en.wikipedia.org")
  }

  @Test(arguments: [false, true])
  func `a preprocessed Safari page takes precedence over a separate link`(typed: Bool) async {
    let other = typed ? provider(url: "https://swift.org/") : provider(text: "See https://swift.org/")
    let request = ShareInput.Request(
      providers: [other, provider(page: "https://example.org/", title: "Example")],
      contextTitle: ""
    )
    let item = await ShareInput.read(request)
    #expect(item == SharedItem(content: .page(URL(string: "https://example.org/")!), title: "Example"))
  }

  @Test func `a link inside shared text is found, and the rest of the text is the title`() async {
    let item = await ShareInput.read(.init(providers: [provider(text: "Read this https://swift.org/blog/")], contextTitle: ""))
    #expect(item.url == URL(string: "https://swift.org/blog/"))
    #expect(item.title == "Read this")
  }

  @Test func `several links ask which one, capped at ten`() async {
    let text = (1...14).map { "https://example.com/\($0)" }.joined(separator: " ")
    let item = await ShareInput.read(.init(providers: [provider(text: text)], contextTitle: ""))
    guard case .links(let urls) = item.content else { Issue.record("expected links"); return }
    #expect(urls.count == ShareInput.linkLimit)
    #expect(item.choosing(urls[2]).url == URL(string: "https://example.com/3"))
  }

  @Test(arguments: ["javascript:alert(document.cookie)", "file:///etc/passwd", "data:text/html,hi"])
  func `script, file and data links are refused by name`(text: String) async {
    let fromURL = await ShareInput.read(.init(providers: [provider(url: text)], contextTitle: ""))
    let fromText = await ShareInput.read(.init(providers: [provider(text: text)], contextTitle: ""))
    let scheme = String(text.prefix { $0 != ":" })
    #expect(fromURL.content == .refused(scheme))
    #expect(fromText.content == .refused(scheme))
  }

  @Test func `an image or nothing at all is unsupported`() async {
    let image = NSItemProvider(item: Data([0x89, 0x50]) as NSData, typeIdentifier: UTType.png.identifier)
    #expect(await ShareInput.read(.init(providers: [image], contextTitle: "")).content == .nothing)
    #expect(await ShareInput.read(.init(providers: [], contextTitle: "")).content == .nothing)
  }

  @Test func `credentials are stripped and long titles are capped`() async {
    let long = String(repeating: "a", count: 2000)
    let item = await ShareInput.read(.init(providers: [provider(page: "https://user:secret@example.com/a", title: long)], contextTitle: ""))
    #expect(item.url == URL(string: "https://example.com/a"))
    #expect(item.title.count == SharedLink.titleLimit)
  }

  @Test func `plain text is still searchable in Ardia`() async {
    let item = await ShareInput.read(.init(providers: [provider(text: "  coffee near work  ")], contextTitle: ""))
    #expect(item.content == .search("coffee near work"))
    #expect(item.url == nil)
  }

  @Test(arguments: ["   ", "Example title"], ["https://example.com/", "https://example.com/with%20spaces"])
  func `one provider prefers its URL to its plain text`(text: String, address: String) async {
    let itemProvider = provider(text: text)
    let url = URL(string: address)!
    itemProvider.registerObject(url as NSURL, visibility: .all)
    let item = await ShareInput.read(.init(providers: [itemProvider], contextTitle: ""))
    #expect(item.content == .page(url))
  }

  @Test(arguments: [false, true])
  func `the URL representation keeps its escaped spaces and trailing comma`(prefixOverLimit: Bool) async {
    let raw = "https://example.com/with%20spaces,"
    let prefix = prefixOverLimit ? String(repeating: " ", count: ShareInput.textLimit) : ""
    let itemProvider = provider(text: prefix + raw)
    itemProvider.registerObject(URL(string: raw)! as NSURL, visibility: .all)
    let item = await ShareInput.read(.init(providers: [itemProvider], contextTitle: ""))
    #expect(item.url?.absoluteString == raw)
    #expect(item.title.isEmpty)
  }

  @Test func `a direct URL comes first and distinct links from a text attachment remain available`() async {
    let primary = URL(string: "https://swift.org/")!
    let other = URL(string: "https://example.org/")!
    let item = await ShareInput.read(.init(
      providers: [provider(text: "See \(other) and \(primary)"), provider(url: primary.absoluteString)],
      contextTitle: ""
    ))
    #expect(item.content == .links([primary, other]))
  }

  @Test(arguments: ["mailto:foo@example.com", "tel:+15550100"])
  func `an unshareable typed URL falls back to the same provider's web link`(address: String) async {
    let itemProvider = provider(text: "See https://swift.org/")
    itemProvider.registerObject(URL(string: address)! as NSURL, visibility: .all)
    let item = await ShareInput.read(.init(providers: [itemProvider], contextTitle: ""))
    #expect(item.url == URL(string: "https://swift.org/"))
    #expect(item.title == "See")
  }

  @Test func `an unshareable typed URL falls back to a plain text search`() async {
    let itemProvider = provider(text: "coffee near work")
    itemProvider.registerObject(URL(string: "mailto:someone@example.com")! as NSURL, visibility: .all)
    let item = await ShareInput.read(.init(providers: [itemProvider], contextTitle: ""))
    #expect(item.content == .search("coffee near work"))
  }

  @Test(arguments: [false, true])
  func `an oversized typed URL blocks only its own provider's fallback`(anotherProvider: Bool) async {
    let address = "https://example.com/" + String(repeating: "a", count: SharedLink.urlLimit)
    let itemProvider = provider(text: "See https://swift.org/")
    itemProvider.registerObject(URL(string: address)! as NSURL, visibility: .all)
    #expect(SharedLink.check(address) == .failure(.tooLong))
    let other = URL(string: "https://apple.com/")!
    let providers = anotherProvider ? [itemProvider, provider(url: other.absoluteString)] : [itemProvider]
    let item = await ShareInput.read(.init(providers: providers, contextTitle: ""))
    #expect(item.content == (anotherProvider ? .page(other) : .refused("https")))
  }

  @Test func `plain text is used when the same provider fails to load its URL`() async {
    let itemProvider = provider(text: "coffee near work")
    itemProvider.registerItem(forTypeIdentifier: UTType.url.identifier) { complete, _, _ in
      complete?(nil, NSError(domain: "ShareInputTests", code: 3))
    }
    let item = await ShareInput.read(.init(providers: [itemProvider], contextTitle: ""))
    #expect(item.content == .search("coffee near work"))
  }

  @Test func `a failed or malformed representation falls back to another representation or provider`() async {
    let fallback = provider(url: "https://swift.org/")
    fallback.registerItem(forTypeIdentifier: UTType.propertyList.identifier) { complete, _, _ in
      complete?(nil, NSError(domain: "ShareInputTests", code: 1))
    }
    fallback.registerItem(forTypeIdentifier: UTType.plainText.identifier) { complete, _, _ in
      complete?(nil, NSError(domain: "ShareInputTests", code: 2))
    }
    let failed = NSItemProvider()
    failed.registerItem(forTypeIdentifier: UTType.propertyList.identifier) { complete, _, _ in
      complete?([:] as NSDictionary, nil)
    }
    let item = await ShareInput.read(.init(providers: [failed, fallback], contextTitle: ""))
    #expect(item.url == URL(string: "https://swift.org/"))
  }

  @Test(arguments: [false, true], [UTType.url.identifier, UTType.plainText.identifier])
  func `a provider that never answers can't hold the sheet past the deadline`(fallback: Bool, type: String) async throws {
    let entries = AsyncStream<Void>.makeStream()
    let expiry = AsyncStream<@Sendable () -> Void>.makeStream()
    let result = AsyncStream<SharedItem>.makeStream()
    defer {
      entries.continuation.finish()
      expiry.continuation.finish()
      result.continuation.finish()
    }
    let start = DispatchTime(uptimeNanoseconds: 0)
    let deadline = start + .seconds(1)
    let clock = Mutex(start)
    let reading = Task {
      let stuck = NSItemProvider()
      if fallback {
        stuck.registerItem(forTypeIdentifier: UTType.propertyList.identifier) { complete, _, _ in
          complete?(nil, NSError(domain: "ShareInputTests", code: 1))
        }
      }
      stuck.registerItem(forTypeIdentifier: type) { _, _, _ in
        entries.continuation.yield(())
        entries.continuation.finish()
      }
      let item = await ShareInput.read(.init(providers: [stuck], contextTitle: ""), endingAt: deadline, now: { clock.withLock { $0 } }, scheduleExpiry: {
        expiry.continuation.yield($0)
        expiry.continuation.finish()
      })
      result.continuation.yield(item)
      result.continuation.finish()
    }
    defer { reading.cancel() }
    let expire = try await shareEvent("the share expiry callback", from: expiry) { reading.cancel() }
    try await shareEvent("the unanswered provider to start", from: entries) { expire() }
    clock.withLock { $0 = deadline + .nanoseconds(1) }
    expire()
    let item = try await shareEvent("the share read after expiry", from: result) { reading.cancel() }
    #expect(item.content == .nothing)
  }

  @Test func `a synchronous provider cannot hold the read after expiry`() async throws {
    let gate = DispatchSemaphore(value: 0)
    defer { gate.signal() }
    let entries = AsyncStream<Void>.makeStream()
    let expiry = AsyncStream<@Sendable () -> Void>.makeStream()
    let result = AsyncStream<SharedItem>.makeStream()
    defer {
      entries.continuation.finish()
      expiry.continuation.finish()
      result.continuation.finish()
    }
    let start = DispatchTime(uptimeNanoseconds: 0)
    let deadline = start + .seconds(1)
    let clock = Mutex(start)
    let reading = Task {
      let stuck = BlockingPropertyListProvider(gate: gate, entry: entries.continuation)
      stuck.registerItem(forTypeIdentifier: UTType.propertyList.identifier) { _, _, _ in }
      let item = await ShareInput.read(.init(providers: [stuck], contextTitle: ""), endingAt: deadline, now: { clock.withLock { $0 } }, scheduleExpiry: {
        expiry.continuation.yield($0)
        expiry.continuation.finish()
      })
      result.continuation.yield(item)
      result.continuation.finish()
    }
    defer { reading.cancel() }
    try await shareEvent("Safari provider entry", from: entries) { gate.signal() }
    let expire = try await shareEvent("the share expiry callback", from: expiry) { gate.signal() }
    clock.withLock { $0 = deadline + .nanoseconds(1) }
    expire()
    let item = try await shareEvent("the share read after expiry", from: result) { gate.signal() }
    #expect(item.content == .nothing)
  }

  @Test func `Safari's oversized result refuses the original URL even when an attachment repeats it`() async {
    let raw = "https://example.com/" + String(repeating: "x", count: ShareInput.safariURLLimit)
    let results: NSDictionary = [ShareInput.preprocessingKey: ["url": "", "title": "Example", "oversized": true]]
    let page = NSItemProvider(item: results, typeIdentifier: UTType.propertyList.identifier)
    let item = await ShareInput.read(.init(providers: [provider(url: raw), page], contextTitle: ""))
    #expect(item.content == .refused("https"))
  }

  @Test(arguments: [(8192, true), (8193, true), (8193, false)])
  func `Safari URL fallback observes the page limit when preprocessing misses the deadline`(length: Int, late: Bool) async throws {
    let prefix = "https://example.com/"
    let url = try #require(URL(string: prefix + String(repeating: "a", count: length - prefix.utf16.count)))
    let start = DispatchTime.now()
    let deadline = start + .seconds(1)
    let clock = Mutex(start)
    let gather = ShareInput.Gather(expected: 2, metadata: [1], deadline: deadline, now: { clock.withLock { $0 } })
    let loaded = await withCheckedContinuation { continuation in
      gather.start(continuation)
      gather.put(.url(url), at: 0, finished: true)
      if late { clock.withLock { $0 = deadline } }
      gather.metadataFailed(at: 1)
      clock.withLock { $0 = deadline }
      gather.expire()
    }
    let expected: SharedItem.Content = late && length > ShareInput.safariURLLimit ? .refused("https") : .page(url)
    #expect(ShareInput.resolve(loaded, contextTitle: "").content == expected)
  }

  @Test(arguments: [("é", 1), ("€", 2), ("😃", 3)])
  func `a split UTF-8 scalar does not discard a link inside the byte limit`(scalar: String, remaining: Int) throws {
    let link = URL(string: "https://example.com/")!
    let prefix = String(repeating: " ", count: 20_000) + link.absoluteString
    let padding = String(repeating: " ", count: ShareInput.textLimit - prefix.utf8.count - remaining)
    let loaded = try #require(ShareInput.text(from: prefix + padding + scalar))
    guard case .text(let bounded) = loaded else { Issue.record("expected text"); return }
    #expect(bounded == prefix + padding)
    #expect(bounded.utf8.count <= ShareInput.textLimit)
    #expect(ShareInput.resolve([loaded], contextTitle: "").url == link)
  }

  @Test func `oversized text is ignored`() {
    #expect(ShareInput.text(from: String(repeating: "a", count: ShareInput.rawTextLimit + 1)) == nil)
    #expect(ShareInput.text(from: String(repeating: "a", count: ShareInput.textLimit * 2)) == .text(String(repeating: "a", count: ShareInput.textLimit)))
    #expect(ShareInput.text(from: "hi") == .text("hi"))
  }
}

struct ShareTargetsTests {
  private let now = Date(timeIntervalSince1970: 1_800_000_000)

  private var snapshot: SystemSnapshot {
    SystemSnapshot(
      isSyncEnabled: true,
      spaces: [
        SystemSpace(id: "personal", name: "Personal", receivers: ["mac-1"]),
        SystemSpace(id: "work", name: "Work", isSelected: true, receivers: ["mac-1", "mac-2"]),
        SystemSpace(id: "trip", name: "Lisbon Trip", receivers: ["mac-1"]),
      ],
      macs: [SystemMac(id: "mac-1", name: "MacBook Pro", lastSeen: now), SystemMac(id: "mac-2", name: "Studio", lastSeen: now.addingTimeInterval(-3 * 86400))]
    )
  }

  @Test func `Spaces list the most recent first, then the selected one, then the Mac's order`() {
    let mac = snapshot.macs![0]
    #expect(ShareTargets.spaces(for: mac, in: snapshot, recents: ShareRecents()).map(\.id) == ["work", "personal", "trip"])
    let recents = ShareRecents().noting(spaceId: "trip", macId: "mac-1")
    #expect(ShareTargets.spaces(for: mac, in: snapshot, recents: recents).map(\.id) == ["trip", "work", "personal"])
    #expect(ShareTargets.spaces(for: snapshot.macs![1], in: snapshot, recents: recents).map(\.id) == ["work"])
  }

  @Test func `the last Mac used is picked again, and a Mac with no Spaces isn't offered`() {
    var withLonely = snapshot
    withLonely.macs?.append(SystemMac(id: "mac-3", name: "Old iMac"))
    let macs = ShareTargets.macs(in: withLonely)
    #expect(macs.map(\.id) == ["mac-1", "mac-2"])
    #expect(ShareTargets.preferredMac(in: macs, recents: ShareRecents(macId: "mac-2"))?.id == "mac-2")
    #expect(ShareTargets.preferredMac(in: macs, recents: ShareRecents(macId: "gone"))?.id == "mac-1")
    #expect(ShareTargets.macs(in: SystemSnapshot(isSyncEnabled: false, spaces: withLonely.spaces, macs: withLonely.macs)).isEmpty)
  }

  @Test func `an older snapshot without Spaces still offers its Macs`() {
    let old = SystemSnapshot(isSyncEnabled: true, sendTargets: [SystemDevice(id: "mac-1", name: "MacBook Pro", kind: .mac)])
    #expect(ShareTargets.macs(in: old).map(\.id) == ["mac-1"])
  }

  @Test func `search matches names without case or accents, and a Mac unseen for a day is offline`() {
    let spaces = snapshot.spaces!
    #expect(ShareTargets.filter(spaces, query: " lisbon ").map(\.id) == ["trip"])
    #expect(ShareTargets.filter(spaces, query: "").count == 3)
    #expect(!ShareTargets.isOffline(snapshot.macs![0], now: now))
    #expect(ShareTargets.isOffline(snapshot.macs![1], now: now))
  }
}

@MainActor
struct ShareSheetModelTests {
  @Test func `switching Macs clears Space search and shows the new Mac's only Space`() {
    let model = ShareSheetModel(store: nil, open: { _, done in done(false) }, finish: {}, cancel: {})
    let spaces = (1...9).map { SystemSpace(id: "space-\($0)", name: "Space \($0)", receivers: ["mac-1"]) }
    let secondSpace = SystemSpace(id: "personal", name: "Personal", receivers: ["mac-2"])
    let snapshot = SystemSnapshot(
      isSyncEnabled: true,
      spaces: spaces + [secondSpace],
      macs: [SystemMac(id: "mac-1", name: "MacBook Pro"), SystemMac(id: "mac-2", name: "Studio")]
    )
    model.show(.loading, snapshot: snapshot)
    #expect(model.isSearchable)
    model.query = "Space 9"
    #expect(model.visibleSpaces.map(\.id) == ["space-9"])
    model.selectMac("mac-2")
    #expect(model.query == "")
    #expect(!model.isSearchable)
    #expect(model.visibleSpaces.map(\.id) == ["personal"])
  }
  @Test(arguments: [false, true])
  func `the Mac picker and Close stay disabled during send and confirmation`(fails: Bool) async throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    if fails {
      try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
      try Data().write(to: store.inboxDirectory)
    }
    let gate = DispatchSemaphore(value: 0)
    let entry = AsyncStream<Void>.makeStream()
    let completed = AsyncStream<Void>.makeStream()
    defer {
      gate.signal()
      entry.continuation.finish()
      completed.continuation.finish()
    }
    var cancellations = 0
    let model = ShareSheetModel(store: store, open: { _, _ in }, finish: {}, cancel: { cancellations += 1 }, now: {
      entry.continuation.yield(())
      entry.continuation.finish()
      gate.wait()
      return .now
    })
    let url = URL(string: "https://example.com/")!
    let macs = [SystemMac(id: "mac-1", name: "MacBook"), SystemMac(id: "mac-2", name: "Studio")]
    let space = SystemSpace(id: "work", name: "Work", receivers: macs.map(\.id))
    let snapshot = SystemSnapshot(isSyncEnabled: true, spaces: [space], macs: macs)
    model.show(SharedItem(content: .page(url)), snapshot: snapshot)
    #expect(model.canInteract)
    model.cancel()
    model.selectMac("mac-1")
    let send = Task {
      await model.send(to: space, wakeOutbox: {})
      completed.continuation.yield(())
      completed.continuation.finish()
    }
    defer { send.cancel() }
    try await shareEvent("send admission", from: entry) { gate.signal() }
    #expect(model.isSending)
    #expect(!model.canInteract)
    model.cancel()
    model.selectMac("mac-2")
    #expect(model.macId == "mac-1")
    #expect(cancellations == 1)
    gate.signal()
    try await shareEvent("send completion", from: completed) { gate.signal() }
    #expect(model.canInteract == fails)
    #expect(model.couldNotSave == fails)
    #expect(model.done == (fails ? nil : .space("work")))
    model.cancel()
    model.selectMac("mac-2")
    #expect(cancellations == (fails ? 2 : 1))
    #expect(model.macId == (fails ? "mac-2" : "mac-1"))
  }

  @Test func `a contended send restores the Mac picker and Close and can be retried`() async throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    let fd = try lockShareRecents(in: directory)
    defer { Darwin.close(fd) }
    let completed = AsyncStream<Void>.makeStream()
    var wakes = 0
    var cancellations = 0
    let model = ShareSheetModel(store: store, open: { _, _ in }, finish: {}, cancel: { cancellations += 1 })
    let url = URL(string: "https://example.com/")!
    let macs = [SystemMac(id: "mac-1", name: "MacBook"), SystemMac(id: "mac-2", name: "Studio")]
    let space = SystemSpace(id: "work", name: "Work", receivers: macs.map(\.id))
    model.show(SharedItem(content: .page(url)), snapshot: SystemSnapshot(isSyncEnabled: true, spaces: [space], macs: macs))

    let send = Task {
      await model.send(to: space) { wakes += 1 }
      completed.continuation.yield(())
      completed.continuation.finish()
    }
    defer { send.cancel() }
    try await shareEvent("send admission to time out", from: completed) { flock(fd, LOCK_UN) }
    #expect(model.couldNotSave)
    #expect(model.canInteract)
    #expect(store.pendingInbox().isEmpty)
    #expect(wakes == 0)
    model.cancel()
    model.selectMac("mac-2")
    #expect(cancellations == 1)
    #expect(model.macId == "mac-2")

    try #require(flock(fd, LOCK_UN) == 0)
    await model.send(to: space) { wakes += 1 }
    #expect(model.done == .space(space.id))
    #expect(!model.couldNotSave)
    #expect(store.pendingInbox().map { $0.device?.id } == ["mac-2"])
    #expect(wakes == 1)
  }

  @Test func `a pending repeat wakes the outbox and a completed repeat does not`() async throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    let at = Date(timeIntervalSince1970: 1_800_000_000)
    let url = try #require(URL(string: "https://swift.org/"))
    let mac = SystemMac(id: "mac", name: "Mac")
    let space = SystemSpace(id: "work", name: "Work", receivers: [mac.id])
    let snapshot = SystemSnapshot(isSyncEnabled: true, spaces: [space], macs: [mac])
    let first = SystemInboxItem(action: .send(to: mac.device), url: url.absoluteString, title: "", created: at, spaceId: space.id)
    #expect(store.enqueueShareSend(first) { at } == .queued)
    var wakes = 0
    for pending in [true, false] {
      if !pending { #expect(await store.finishShareSend(first.id) { at.addingTimeInterval(8) }) }
      let model = ShareSheetModel(store: store, open: { _, _ in }, finish: {}, cancel: {}, now: {
        #expect(!Thread.isMainThread)
        return at.addingTimeInterval(9)
      })
      model.show(SharedItem(content: .page(url)), snapshot: snapshot)
      await model.send(to: space) { wakes += 1 }
      #expect(model.done == .space(space.id))
      #expect(wakes == 1)
      #expect(store.pendingInbox().map(\.id) == (pending ? [first.id] : []))
    }
  }

}

struct ShareTitleTests {
  @Test func `a long Mac name keeps its start and end in the title`() {
    #expect(ShareTargets.titleName("MacBook Pro") == "MacBook Pro")
    let long = "Studio Office Very Long MacBook Pro 16 inch"
    let short = ShareTargets.titleName(long)
    #expect(short.count == ShareTargets.titleNameLimit)
    #expect(short == "Studio Offic\u{2026}Pro 16 inch")
  }

  @Test func `a title containing a credentialed URL drops the username and password`() {
    let raw = "https://alice:secret@example.com/path"
    let expected = "https://example.com/path"
    let page = ShareInput.resolve([.page(url: raw, title: raw)], contextTitle: "")
    let context = ShareInput.resolve([.url(URL(string: raw)!)], contextTitle: "Read \(raw) today")
    #expect(page.url?.absoluteString == expected)
    #expect(page.title.isEmpty)
    #expect(context.url?.absoluteString == expected)
    #expect(context.title == "Read \(expected) today")
  }

  @Test(arguments: [
    ("https://a:b@example.com/?next=https://c:d@example.net/", "https://example.com/?next=https://example.net/"),
    ("https://a:b@example.com/?next=https%3A%2F%2Fc%3Ad%40example.net%2F", "https://example.com/?next=https%3A%2F%2Fexample.net%2F"),
    ("https://example.com/?next=https%3A%2F%2Fuser%3Apass@example.net%2F", "https://example.com/?next=https%3A%2F%2Fexample.net%2F"),
    ("https://example.com/?next=https://user:p%2Fss@example.net/", "https://example.com/?next=https://example.net/"),
    ("https://example.com/?next=https://user%3Apass%40example.net/", "https://example.com/?next=https://example.net/"),
    ("https://example.com/#next=https://user:p%26ss@example.net/", "https://example.com/#next=https://example.net/"),
    ("https://example.com/?next=https://docs.example.net&contact=user@example.org", "https://example.com/?next=https://docs.example.net&contact=user@example.org"),
    ("https://example.com/?next=https://example.net&email=alice@corp.example", "https://example.com/?next=https://example.net&email=alice@corp.example"),
    ("https://example.com/#next=https%3A%2F%2Fuser%3Apass%40example.net%2F", "https://example.com/#next=https%3A%2F%2Fexample.net%2F"),
    ("https://example.com/?next=https%3A%2F%2Fexample.net%26email=alice%40corp.example", "https://example.com/?next=https%3A%2F%2Fexample.net%26email=alice%40corp.example"),
    ("https://example.com/?next=https://example.net%3Femail=alice%40corp.example", "https://example.com/?next=https://example.net%3Femail=alice%40corp.example"),
    ("https://example.com/?next=%C3%A9%20https%3A%2F%2Fu%3Ap%40example.net%2F", "https://example.com/?next=%C3%A9%20https%3A%2F%2Fexample.net%2F"),
    ("https://example.com/?next=https://redirect.example.net/?next=https://user:pass@example.org/", "https://example.com/?next=https://redirect.example.net/?next=https://example.org/"),
    ("https://example.com/?next=https://a:b@example.net/%20https://c:d@example.org/", "https://example.com/?next=https://example.net/%20https://example.org/"),
    ("https://example.com/#next=https%3A%2F%2Fuser%3Ap%26ss%40example.net%2F&contact=user@example.org", "https://example.com/#next=https%3A%2F%2Fexample.net%2F&contact=user@example.org"),
    ("https://example.com/?next=https%3A%2F%2Fredirect.example.net%2F%3Fnext%3Dhttps%253A%252F%252Fuser%253Apass%2540example.org%252F", "https://example.com/?next=https%3A%2F%2Fredirect.example.net%2F%3Fnext%3Dhttps%253A%252F%252Fexample.org%252F"),
    ("https://example.com/?next=https://user%40mail:pass@example.net/", "https://example.com/?next=https://example.net/"),
    ("https://example.com/?next=https%3A%2F%2Fuser%3Apass%2540end%40example.net%2F", "https://example.com/?next=https%3A%2F%2Fexample.net%2F"),
    ("https://example.com/?next=https://user%20name:pass@example.net/", "https://example.com/?next=https://example.net/"),
    ("https://example.com/?next=https%3A%2F%2Fuser%2520name%3Apass%40example.net%2F", "https://example.com/?next=https%3A%2F%2Fexample.net%2F"),
    ("https://example.com/?next=https%253A%252F%252Fuser%252520name%253Apass%2540example.net%252F", "https://example.com/?next=https%253A%252F%252Fexample.net%252F"),
    ("https://example.com/?next=https://demo+@example.net/path", "https://example.com/?next=https://example.net/path"),
    ("https://example.com/?next=https://demo+@example.net", "https://example.com/?next=https://example.net"),
    ("https://example.com/?next=https://owner:1234%20@support", "https://example.com/?next=https://support"),
    ("https://example.com/?next=https%3A%2F%2Fowner%3A1234%2520%40support", "https://example.com/?next=https%3A%2F%2Fsupport"),
    ("https://example.com/?next=https://owner:1234+@support", "https://example.com/?next=https://support"),
    ("https://example.com/?next=https://demo+@intranet/path", "https://example.com/?next=https://intranet/path"),
    ("https://example.com/?next=https%3A%2F%2Fdemo%2B%40example.net%2Fpath", "https://example.com/?next=https%3A%2F%2Fexample.net%2Fpath"),
    ("https://example.com/?next=https%3A%2F%2Fdemo+%40example.net%2Fpath", "https://example.com/?next=https%3A%2F%2Fexample.net%2Fpath"),
    ("https://example.org/#caption=https://docs.example.net:8443%20@support", "https://example.org/#caption=https://docs.example.net:8443%20@support"),
    ("https://example.org/#caption=https://docs.example.net:443%20@support,", "https://example.org/#caption=https://docs.example.net:443%20@support,"),
    ("https://example.org/#caption=https://docs.example.net%20@support,", "https://example.org/#caption=https://docs.example.net%20@support,"),
    ("https://example.org/#caption=https://docs.example.net%20@support.", "https://example.org/#caption=https://docs.example.net%20@support."),
    ("https://example.org/#caption=https://localhost:8443+@support;", "https://example.org/#caption=https://localhost:8443+@support;"),
    ("https://example.org/#caption=https://%5B%3A%3A1%5D:8443%20@support!", "https://example.org/#caption=https://%5B%3A%3A1%5D:8443%20@support!"),
    ("https://example.com/?next=https://docs.example.net:65536%20@support", "https://example.com/?next=https://support"),
    ("https://example.com/?next=https://docs.example.net%20user:443%20@support", "https://example.com/?next=https://support"),
    ("https://example.com/#caption=https%253A%252F%252Fdocs.example.net%253A8443%2520%2540support", "https://example.com/#caption=https%253A%252F%252Fdocs.example.net%253A8443%2520%2540support"),
    ("https://example.com/#caption=https%3A%2F%2Fdocs.example.net%2B%40support", "https://example.com/#caption=https%3A%2F%2Fdocs.example.net%2B%40support"),
    ("https://example.com/?next=https%3A%2F%2Fredirect.example.net%2F%23next%3Dhttps%253A%252F%252Fuser%253Ap%252526ss%2540example.org%252F&other=1", "https://example.com/?next=https%3A%2F%2Fredirect.example.net%2F%23next%3Dhttps%253A%252F%252Fexample.org%252F&other=1"),
    ("https://example.com/?next=https://user:pass%20word%3Aend@example.net/", "https://example.com/?next=https://example.net/"),
    ("https://example.com/?next=https://user%3Apass%20word%3Aend%40example.net/", "https://example.com/?next=https://example.net/"),
    ("https://example.com/?next=https%3A%2F%2Fuser%3Apass%2520word%253Aend%40example.net%2F", "https://example.com/?next=https%3A%2F%2Fexample.net%2F"),
    ("https://example.com/?next=https%253A%252F%252Fuser%253Apass%252520word%25253Aend%2540example.net%252F", "https://example.com/?next=https%253A%252F%252Fexample.net%252F"),
    ("https://example.com/#caption=https://docs.example.net%20@support", "https://example.com/#caption=https://docs.example.net%20@support"),
    ("https://example.org/#caption=https://docs.example.net+@support", "https://example.org/#caption=https://docs.example.net+@support"),
    ("https://example.com/#caption=https%3A%2F%2Fdocs.example.net%20%40support", "https://example.com/#caption=https%3A%2F%2Fdocs.example.net%20%40support"),
    ("https://example.com/?urls=https://docs.example.net%20https://user:pass@example.org/path&other=1", "https://example.com/?urls=https://docs.example.net%20https://example.org/path&other=1"),
  ])
  func `the shared URL and title drop outer and nested credentials`(raw: String, expected: String) {
    let item = ShareInput.resolve([.page(url: raw, title: raw)], contextTitle: "")
    #expect(item.url?.absoluteString == expected)
    #expect(item.title.isEmpty)
    let context = ShareInput.resolve([.url(URL(string: raw)!)], contextTitle: "Read \(raw) today")
    #expect(context.title == "Read \(expected) today")
    for credentials in ["a:b", "c:d", "c%3Ad"] {
      #expect(item.url?.absoluteString.contains(credentials) == false)
      #expect(!context.title.contains(credentials))
    }
  }

  @Test func `repeated encoded boundaries keep the last authority separate`() {
    let prefix = "https://example.com/?urls=" + String(repeating: "https://docs.example.net%20", count: 1000)
    let raw = prefix + "https://user:pass@example.org/"
    let expected = prefix + "https://example.org/"
    #expect(SharedLink.sendable(raw)?.absoluteString == expected)
    #expect(SharedLink.title(raw) == SharedLink.title(expected))
  }

  @Test func `a Space without an icon shows its initial`() {
    #expect(ShareTargets.initial(of: " personal") == "P")
    #expect(ShareTargets.initial(of: "  ") == nil)
  }
}

private func lockShareRecents(in directory: URL) throws -> Int32 {
  try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
  let lock = directory.appending(path: ".share-recents.lock")
  let fd = lock.withUnsafeFileSystemRepresentation { Darwin.open($0!, O_CREAT | O_RDWR | O_CLOEXEC, 0o600) }
  try #require(fd >= 0)
  guard flock(fd, LOCK_EX | LOCK_NB) == 0 else {
    Darwin.close(fd)
    throw POSIXError(.EWOULDBLOCK)
  }
  return fd
}

struct ShareRecentsTests {
  private let at = Date(timeIntervalSince1970: 1_800_000_000)

  private func send(_ page: String, to space: String? = "work") -> SystemInboxItem {
    SystemInboxItem(action: .send(to: SystemDevice(id: "mac-1", name: "Mac", kind: .mac)), url: "https://swift.org/\(page)", title: "", created: at, spaceId: space)
  }

  @Test func `A B A sends the same page to the same destination only once per window`() {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    let first = send("A")
    let sameSpace = send("B")
    let otherSpace = send("A", to: nil)
    #expect(store.enqueueShareSend(first) { at } == .queued)
    #expect(store.enqueueShareSend(sameSpace) { at.addingTimeInterval(1) } == .queued)
    #expect(store.enqueueShareSend(send("A")) { at.addingTimeInterval(9) } == .pending)
    #expect(store.enqueueShareSend(otherSpace) { at.addingTimeInterval(9) } == .queued)
    #expect(store.enqueueShareSend(send("A", to: nil)) { at.addingTimeInterval(9) } == .pending)
    #expect(Set(store.pendingInbox().map(\.id)) == [first.id, sameSpace.id, otherSpace.id])
    #expect(store.enqueueShareSend(send("A")) { at.addingTimeInterval(10) } == .pending)
    #expect(store.pendingInbox().count == 3)
  }

  @Test func `an expired inbox send does not suppress a new attempt`() {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    let expired = send("A")
    let retry = send("A")
    #expect(store.enqueueShareSend(expired) { at } == .queued)
    #expect(store.enqueueShareSend(retry) { at.addingTimeInterval(SystemStore.inboxLifetime) } == .queued)
    #expect(store.contains(retry.id))
  }

  @Test func `delivery records a receipt without changing the Mac or Space order`() async {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    let first = send("A")
    var otherMac = send("C", to: "home")
    otherMac.action = .send(to: SystemDevice(id: "mac-2", name: "Studio", kind: .mac))
    #expect(store.enqueueShareSend(first) { at } == .queued)
    #expect(store.enqueueShareSend(send("B", to: "personal")) { at.addingTimeInterval(1) } == .queued)
    #expect(store.enqueueShareSend(otherMac) { at.addingTimeInterval(2) } == .queued)
    let before = store.loadShareRecents()
    #expect(await store.finishShareSend(first.id) { at.addingTimeInterval(15) })
    let after = store.loadShareRecents()
    #expect(after.macId == before.macId)
    #expect(after.uses == before.uses)
    #expect(store.enqueueShareSend(send("A")) { at.addingTimeInterval(16) } == .duplicate)
  }

  @Test func `a failed inbox write leaves no recent send`() throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    let files = FileManager.default
    defer { try? files.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    try files.createDirectory(at: directory, withIntermediateDirectories: true)
    try Data().write(to: store.inboxDirectory)
    #expect(store.enqueueShareSend(send("A")) { at } == .failed)
    #expect(!files.fileExists(atPath: store.shareRecentsURL.path(percentEncoded: false)))
    try files.removeItem(at: store.inboxDirectory)
    #expect(store.enqueueShareSend(send("A")) { at.addingTimeInterval(1) } == .queued)
  }

  @Test func `a failed recents write still deduplicates pending and delivered sends`() async throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    let files = FileManager.default
    defer { try? files.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    try files.createDirectory(at: store.shareRecentsURL, withIntermediateDirectories: true)
    let first = send("A")
    #expect(store.enqueueShareSend(first) { at } == .queued)
    #expect(store.loadShareRecents() == ShareRecents())
    #expect(store.enqueueShareSend(send("A")) { at.addingTimeInterval(12) } == .pending)
    #expect(store.pendingInbox().map(\.id) == [first.id])
    try files.removeItem(at: store.shareRecentsURL)
    #expect(await store.finishShareSend(first.id) { at.addingTimeInterval(12) })
    #expect(store.enqueueShareSend(send("A")) { at.addingTimeInterval(21) } == .duplicate)
    #expect(store.pendingInbox().isEmpty)
    #expect(store.enqueueShareSend(send("A")) { at.addingTimeInterval(22) } == .queued)
  }

  @Test func `a failed delivery receipt write keeps the inbox entry for finalization`() async throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    let files = FileManager.default
    defer { try? files.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    try files.createDirectory(at: store.shareRecentsURL.appending(path: "child"), withIntermediateDirectories: true)
    let first = send("A")
    #expect(store.enqueueShareSend(first) { at } == .queued)
    #expect(!(await store.finishShareSend(first.id) { at }))
    #expect(store.contains(first.id))
    #expect(store.enqueueShareSend(send("A")) { at.addingTimeInterval(1) } == .pending)

    try files.removeItem(at: store.shareRecentsURL)
    #expect(await store.finishShareSend(first.id) { at })
    #expect(!store.contains(first.id))
    #expect(store.enqueueShareSend(send("A")) { at.addingTimeInterval(1) } == .duplicate)
  }

  @Test(arguments: [true, false])
  func `acknowledging a rejection clears or overrides a stale receipt`(canClearReceipt: Bool) async throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    let files = FileManager.default
    let path = directory.path(percentEncoded: false)
    defer {
      try? files.setAttributes([.posixPermissions: 0o700], ofItemAtPath: path)
      try? files.removeItem(at: directory)
    }
    let store = SystemStore(directory: directory)
    let first = send("A")
    #expect(store.enqueueShareSend(first) { at } == .queued)
    let data = try writeReceipt(for: first, in: store)
    try files.setAttributes([.posixPermissions: 0o500], ofItemAtPath: path)
    #expect(await store.finishShareSend(first.id, rejecting: .missingSpace))
    #expect(try Data(contentsOf: store.shareRecentsURL) == data)
    let notice = try #require(store.inboxItem(first.id))
    #expect(notice.failure == .missingSpace)
    #expect(ShareDelivery.needsSurfacing(notice))
    #expect(!store.hasPendingSends)
    if canClearReceipt {
      try files.setAttributes([.posixPermissions: 0o700], ofItemAtPath: path)
    }
    #expect(await store.acknowledgeFailure(first.id, failure: .missingSpace))
    #expect(store.contains(first.id) == !canClearReceipt)
    if let retained = store.inboxItem(first.id) { #expect(!ShareDelivery.needsSurfacing(retained)) }
    let retry = send("A")
    #expect(store.enqueueShareSend(retry) { at.addingTimeInterval(1) } == .queued)
    #expect(store.contains(retry.id))
    if !canClearReceipt {
      try files.setAttributes([.posixPermissions: 0o700], ofItemAtPath: path)
      #expect(await store.acknowledgeFailure(first.id, failure: .missingSpace))
      #expect(!store.contains(first.id))
    }
  }

  @Test func `a rejection is saved and surfaced while recents is locked`() async throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    var first = send("A")
    first.submitted = true
    first.submittedSpaceId = "work"
    try #require(store.enqueueShareSend(first) { at } == .queued)

    let fd = try lockShareRecents(in: directory)
    defer { Darwin.close(fd) }
    #expect(await store.finishShareSend(first.id, rejecting: .missingSpace))
    let notice = try #require(store.pendingShareFailures().first)
    #expect(notice.id == first.id)
    #expect(notice.failure == .missingSpace)
    #expect(notice.submitted == true)
    #expect(!store.hasPendingSends)
    try #require(flock(fd, LOCK_UN) == 0)
    #expect(store.pendingShareFailures().map(\.id) == [first.id])
  }

  @Test func `acknowledging under contention hides the failure and cleans up after unlock`() async throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    let first = send("A")
    try #require(store.enqueueShareSend(first) { at } == .queued)
    try #require(await store.finishShareSend(first.id, rejecting: .missingSpace))
    let stale = try writeReceipt(for: first, in: store)
    #expect(store.pendingShareFailures().first?.id == first.id)

    let fd = try lockShareRecents(in: directory)
    defer { Darwin.close(fd) }
    let unlocked = AsyncStream<Void>.makeStream()
    let stream = unlocked.stream
    let acknowledged = await store.acknowledgeFailure(first.id, failure: .missingSpace) { _ in
      var iterator = stream.makeAsyncIterator()
      _ = await iterator.next()
    }
    #expect(acknowledged)
    #expect(store.pendingShareFailures().isEmpty)
    #expect(store.inboxItem(first.id)?.surfaced == true)
    #expect(try Data(contentsOf: store.shareRecentsURL) == stale)

    try #require(flock(fd, LOCK_UN) == 0)
    unlocked.continuation.yield()
    unlocked.continuation.finish()
    let deadline = ContinuousClock.now + .seconds(5)
    while store.contains(first.id) && ContinuousClock.now < deadline {
      try await Task.sleep(for: .milliseconds(10))
    }
    #expect(!store.contains(first.id))
    #expect(try Data(contentsOf: store.shareRecentsURL) != stale)
    #expect(store.pendingShareFailures().isEmpty)
    #expect(store.enqueueShareSend(send("A")) { at.addingTimeInterval(1) } == .queued)
  }

  #if os(macOS)
  @Test(arguments: [false, true])
  func `a failed surfaced write permits deletion only when the receipt is safe`(hasStaleReceipt: Bool) async throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    let files = FileManager.default
    let path = directory.path(percentEncoded: false)
    defer {
      try? files.setAttributes([.posixPermissions: 0o700], ofItemAtPath: path)
      try? files.removeItem(at: directory)
    }
    let store = SystemStore(directory: directory)
    let first = send("A")
    try #require(store.enqueueShareSend(first) { at } == .queued)
    try #require(await store.finishShareSend(first.id, rejecting: .missingSpace))
    if hasStaleReceipt { _ = try writeReceipt(for: first, in: store) }
    let chmod = Process()
    chmod.executableURL = URL(filePath: "/bin/chmod")
    chmod.arguments = ["+a", "user:\(NSUserName()) deny add_file", store.inboxDirectory.path(percentEncoded: false)]
    try chmod.run()
    chmod.waitUntilExit()
    try #require(chmod.terminationStatus == 0)
    var item = try #require(store.inboxItem(first.id))
    item.surfaced = true
    try #require(!store.update(item))
    if hasStaleReceipt { try files.setAttributes([.posixPermissions: 0o500], ofItemAtPath: path) }

    #expect(await store.acknowledgeFailure(first.id, failure: .missingSpace) == !hasStaleReceipt)
    #expect(store.contains(first.id) == hasStaleReceipt)
    #expect(store.pendingShareFailures().map(\.id) == (hasStaleReceipt ? [first.id] : []))
  }
  #endif

  @MainActor
  @Test(arguments: [false, true])
  func `a delivered notification is acknowledged before rechecking activity for the next failure`(staysActive: Bool) async throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    let delivered = send("A")
    let pending = send("B")
    try #require(store.enqueueShareSend(delivered) { at } == .queued)
    try #require(store.enqueueShareSend(pending) { at.addingTimeInterval(1) } == .queued)
    try #require(await store.finishShareSend(delivered.id, rejecting: .missingSpace))
    try #require(await store.finishShareSend(pending.id, rejecting: .missingSpace))
    var cancelled: [UUID] = []

    let notice = await store.nextShareFailure(
      isAppActive: { staysActive || store.contains(delivered.id) },
      wasDelivered: { id, _ in id == delivered.id },
      cancelPending: { id, _ in cancelled.append(id) }
    )

    #expect(!store.contains(delivered.id))
    #expect(notice?.id == (staysActive ? pending.id : nil))
    #expect(cancelled == (staysActive ? [pending.id] : []))
  }

  private func writeReceipt(for item: SystemInboxItem, in store: SystemStore) throws -> Data {
    let url = try #require(item.url.flatMap(URL.init(string:)))
    let device = try #require(item.device)
    let key = ShareRecents.key(url: url, macId: device.id, spaceId: item.spaceId)
    let data = try store.loadShareRecents().recording(key, at: at, id: item.id).encoded()
    try data.write(to: store.shareRecentsURL)
    return data
  }

  @Test(arguments: [false, true])
  func `the next drain unlinks only sends with a delivery receipt`(isDelivered: Bool) throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    let delivered = send("A")
    let pending = send("B")
    try #require(store.enqueueShareSend(delivered) { at } == .queued)
    try #require(store.enqueueShareSend(pending) { at.addingTimeInterval(1) } == .queued)
    var receipt = try writeReceipt(for: delivered, in: store)
    if !isDelivered {
      var legacy = try #require(JSONSerialization.jsonObject(with: receipt) as? [String: Any])
      var sends = try #require(legacy["sends"] as? [[String: Any]])
      sends[0].removeValue(forKey: "delivered")
      legacy["sends"] = sends
      receipt = try JSONSerialization.data(withJSONObject: legacy)
      try receipt.write(to: store.shareRecentsURL)
    }
    let repeatStatus: ShareRecents.EnqueueResult = isDelivered ? .duplicate : .pending
    #expect(store.contains(delivered.id))
    #expect(store.enqueueShareSend(send("A")) { at.addingTimeInterval(1) } == repeatStatus)

    #expect(store.pendingShareSendsForDrain().map(\.id) == (isDelivered ? [pending.id] : [delivered.id, pending.id]))
    #expect(store.contains(delivered.id) == !isDelivered)
    #expect(try Data(contentsOf: store.shareRecentsURL) == receipt)
    #expect(store.enqueueShareSend(send("A")) { at.addingTimeInterval(9) } == repeatStatus)
  }

  @Test func `delivery receipts keep a full outbox within the repeat window`() async {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    let sends = (0..<SystemStore.inboxCapacity).map { send("page-\($0)", to: "space-\($0)") }
    for item in sends {
      #expect(store.enqueueShareSend(item) { at } == .queued)
      #expect(await store.finishShareSend(item.id) { at })
    }
    #expect(store.loadShareRecents().uses.count == ShareRecents.limit)
    #expect(store.enqueueShareSend(send("page-0", to: "space-0")) { at.addingTimeInterval(9) } == .duplicate)
    #expect(store.pendingInbox().isEmpty)
    #expect(store.enqueueShareSend(send("page-0", to: "space-0")) { at.addingTimeInterval(10) } == .queued)
  }

  @Test(arguments: [false, true])
  func `outbox finalization can retry after lock contention`(cancel: Bool) async throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    let first = send("A")
    #expect(store.enqueueShareSend(first) { at } == .queued)
    let fd = try lockShareRecents(in: directory)
    defer { Darwin.close(fd) }
    let finalization = Task { await store.finishShareSend(first.id) { at } }
    if cancel { finalization.cancel() }
    #expect(!(await finalization.value))
    #expect(store.contains(first.id))
    try #require(flock(fd, LOCK_UN) == 0)
    #expect(await store.finishShareSend(first.id) { at })
    #expect(!store.contains(first.id))
    #expect(store.enqueueShareSend(send("A")) { at.addingTimeInterval(1) } == .duplicate)
  }

  @MainActor
  @Test func `terminal share transactions leave the main thread`() async {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    let first = send("A")
    #expect(store.enqueueShareSend(first) { at } == .queued)
    let saved = await store.finishShareSend(first.id) {
      #expect(!Thread.isMainThread)
      return at
    }
    #expect(saved)
  }

  @Test func `a terminally rejected send can be attempted again inside the repeat window`() async {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    let first = send("A")
    let second = send("A")
    #expect(store.enqueueShareSend(first) { at } == .queued)
    #expect(await store.finishShareSend(first.id, rejecting: .missingSpace))
    #expect(store.inboxItem(first.id)?.failure == .missingSpace)
    #expect(store.enqueueShareSend(second) { at.addingTimeInterval(1) } == .queued)
    #expect(store.contains(second.id))
  }

  @Test func `a timestamp in the future cannot suppress a send`() {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    #expect(store.enqueueShareSend(send("A")) { at.addingTimeInterval(60) } == .queued)
    #expect(store.enqueueShareSend(send("A")) { at } == .queued)
    #expect(store.enqueueShareSend(send("A")) { at.addingTimeInterval(1) } == .pending)
    #expect(store.pendingInbox().count == 2)
  }

  @Test func `recents keep one entry per Space and stay bounded`() {
    var recents = ShareRecents()
    for index in 0..<50 { recents = recents.noting(spaceId: "s\(index % 40)", macId: "mac-1") }
    #expect(recents.uses.count == ShareRecents.limit)
    #expect(Set(recents.uses.map(\.spaceId)).count == recents.uses.count)
  }

  @Test func `concurrent extensions preserve distinct sends and suppress duplicate sends`() async throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    let sends = (0..<16).flatMap { index in (0..<3).map { _ in send("page-\(index)", to: "space-\(index)") } }
    let outcomes = await withTaskGroup(of: Bool.self, returning: [Bool].self) { group in
      for item in sends { group.addTask { store.enqueueShareSend(item) { at } != .failed } }
      var results: [Bool] = []
      for await result in group { results.append(result) }
      return results
    }
    #expect(outcomes.allSatisfy { $0 })
    #expect(store.pendingInbox().count == 16)
    #expect(Set(store.loadShareRecents().uses.map(\.spaceId)) == Set((0..<16).map { "space-\($0)" }))
    try Data(count: ShareRecents.fileSizeLimit + 1).write(to: store.shareRecentsURL)
    #expect(store.loadShareRecents() == ShareRecents())
  }
}

struct ShareOpenHandoffTests {
  @MainActor
  @Test func `signed handoffs and the inbox deduplicate by request even when pages repeat`() throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    let key = try #require(SystemLinkKey.stored(in: directory))
    let at = Date(timeIntervalSince1970: 1_800_000_000)
    let firstPage = try #require(URL(string: "https://example.com/"))
    let otherPage = try #require(URL(string: "https://example.net/"))
    var opens = RecentOpens()
    for (index, url) in [firstPage, otherPage, firstPage].enumerated() {
      let item = SystemInboxItem(action: .open, url: url.absoluteString, title: "", created: at)
      let link = ShareOpenHandoff.link(to: url, id: item.id, key: key)
      let id = try #require(ShareOpenHandoff.requestID(link))
      let now = at.addingTimeInterval(Double(index))
      #expect(SystemLinkKey.isSigned(link, by: key))
      let admitted = opens.begin(id, now: now)
      #expect(admitted)
      #expect(store.enqueue(item))
      let inboxItem = try #require(store.pendingShareOpens(now: now).first)
      #expect(inboxItem.id == id)
      let admittedAgain = opens.begin(inboxItem.id, now: now)
      #expect(!admittedAgain)
      opens.acknowledge(inboxItem.id, now: now, store: store)
      var tampered = try #require(URLComponents(url: link, resolvingAgainstBaseURL: false))
      tampered.queryItems = tampered.queryItems?.map { $0.name == "id" ? URLQueryItem(name: "id", value: UUID().uuidString) : $0 }
      #expect(!SystemLinkKey.isSigned(try #require(tampered.url), by: key))
    }
  }

  @Test func `draining a batch of opens keeps earlier request IDs in the repeat window`() {
    let now = Date(timeIntervalSince1970: 1_800_000_000)
    let first = UUID()
    var recent = RecentOpens()
    let admitted = recent.begin(first, now: now)
    #expect(admitted)
    recent.acknowledge(first, now: now)
    for _ in 0..<SystemStore.inboxCapacity {
      let id = UUID()
      let next = recent.begin(id, now: now)
      #expect(next)
      recent.acknowledge(id, now: now)
    }
    let repeated = recent.begin(first, now: now.addingTimeInterval(9))
    #expect(!repeated)
    let expired = recent.begin(first, now: now.addingTimeInterval(10))
    #expect(expired)
  }

  @MainActor
  @Test func `a signed direct open is not replayed when removing its fallback fails`() throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    let store = SystemStore(directory: directory)
    let files = FileManager.default
    defer {
      try? files.setAttributes([.posixPermissions: 0o700], ofItemAtPath: store.inboxDirectory.path(percentEncoded: false))
      try? files.removeItem(at: directory)
    }
    let now = Date(timeIntervalSince1970: 1_800_000_000)
    let key = try #require(SystemLinkKey.stored(in: directory))
    let direct = SystemInboxItem(action: .open, url: "https://swift.org/", title: "", created: now)
    let failed = SystemInboxItem(action: .open, url: "https://example.com/", title: "", created: now)
    ShareOpenHandoff.open(direct, store: store, using: { url, complete in
      #expect(SystemLinkKey.isSigned(url, by: key))
      #expect(ShareOpenHandoff.requestID(url) == direct.id)
      #expect(store.recordShareOpen(direct.id))
      do {
        try files.setAttributes([.posixPermissions: 0o500], ofItemAtPath: store.inboxDirectory.path(percentEncoded: false))
        complete(true)
      } catch {
        Issue.record(error)
      }
    }, done: { #expect($0 == .opened) })
    #expect(store.contains(direct.id))
    let onRestart = SystemStore(directory: directory)
    #expect(onRestart.pendingShareOpens(now: now.addingTimeInterval(20)).isEmpty)
    #expect(onRestart.contains(direct.id))
    try files.setAttributes([.posixPermissions: 0o700], ofItemAtPath: store.inboxDirectory.path(percentEncoded: false))
    ShareOpenHandoff.open(failed, store: store, using: { _, complete in complete(false) }, done: { #expect($0 == .queued) })
    #expect(onRestart.pendingShareOpens(now: now.addingTimeInterval(21)) == [failed])
    #expect(onRestart.pendingInbox() == [failed])
  }

  @Test func `an interrupted open survives a restart before JS acknowledges it`() throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    let files = FileManager.default
    let store = SystemStore(directory: directory)
    defer {
      try? files.setAttributes([.posixPermissions: 0o700], ofItemAtPath: store.inboxDirectory.path(percentEncoded: false))
      try? files.removeItem(at: directory)
    }
    let now = Date.now
    let item = SystemInboxItem(action: .open, url: "https://example.com/", title: "", created: now)
    #expect(store.enqueue(item))
    #expect(store.pendingShareOpens(now: now) == [item])
    var interrupted = RecentOpens()
    let admitted = interrupted.begin(item.id, now: now, store: store)
    let duplicate = interrupted.begin(item.id, now: now.addingTimeInterval(11), store: store)
    #expect(admitted)
    #expect(!duplicate)
    #expect(!store.hasConsumedShareOpen(item.id))

    let restarted = SystemStore(directory: directory)
    let recovered = try #require(restarted.pendingShareOpens(now: now).first)
    var receiver = RecentOpens()
    let admittedAgain = receiver.begin(recovered.id, now: now, store: restarted)
    #expect(admittedAgain)
    let inboxPath = store.inboxDirectory.path(percentEncoded: false)
    try files.setAttributes([.posixPermissions: 0o500], ofItemAtPath: inboxPath)
    receiver.acknowledge(recovered.id, now: now, store: restarted)
    #expect(restarted.contains(item.id))
    #expect(restarted.hasConsumedShareOpen(item.id))

    try files.setAttributes([.posixPermissions: 0o700], ofItemAtPath: inboxPath)
    let afterAcceptance = SystemStore(directory: directory)
    #expect(afterAcceptance.pendingShareOpens(now: now).isEmpty)
    #expect(!afterAcceptance.contains(item.id))
    #expect(afterAcceptance.hasConsumedShareOpen(item.id))
    var freshReceiver = RecentOpens()
    let admittedAfterCleanup = freshReceiver.begin(item.id, now: now.addingTimeInterval(20), store: afterAcceptance)
    #expect(!admittedAfterCleanup)
  }

  @Test func `cleanup retries after a receipt write and inbox removal both fail`() throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    let files = FileManager.default
    let store = SystemStore(directory: directory)
    let inboxPath = store.inboxDirectory.path(percentEncoded: false)
    defer {
      try? files.setAttributes([.posixPermissions: 0o700], ofItemAtPath: inboxPath)
      try? files.removeItem(at: directory)
    }
    let now = Date.now
    let item = SystemInboxItem(action: .open, url: "https://example.com/", title: "", created: now)
    #expect(store.enqueue(item))
    let receipts = directory.appending(path: "ConsumedOpens")
    try Data().write(to: receipts)
    try files.setAttributes([.posixPermissions: 0o500], ofItemAtPath: inboxPath)
    var receiver = RecentOpens()
    let admitted = receiver.begin(item.id, now: now, store: store)
    #expect(admitted)
    receiver.acknowledge(item.id, now: now, store: store)
    #expect(store.pendingShareOpens(now: now) == [item])
    #expect(!store.hasConsumedShareOpen(item.id))

    receiver.retryCleanup(in: store)
    let retry = receiver.begin(item.id, now: now.addingTimeInterval(20), store: store)
    #expect(!retry)
    try files.removeItem(at: receipts)
    try files.setAttributes([.posixPermissions: 0o700], ofItemAtPath: inboxPath)
    receiver.retryCleanup(in: store)
    #expect(!store.contains(item.id))
    #expect(store.hasConsumedShareOpen(item.id))
  }

  @MainActor
  @Test(arguments: [(false, false), (true, false), (true, true)])
  func `the fallback remains until the app accepts the signed request`(succeeded: Bool, consumed: Bool) throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    let url = try #require(URL(string: "https://swift.org/"))
    let item = SystemInboxItem(action: .open, url: url.absoluteString, title: "")
    var finishOpen: (@MainActor (Bool) -> Void)?
    var outcome: ShareOpenHandoff.Result?
    ShareOpenHandoff.open(item, store: store, using: { link, complete in
      #expect(SystemLink(link) == .open(url))
      #expect(ShareOpenHandoff.requestID(link) == item.id)
      #expect(SystemLinkKey.isSigned(link, by: SystemLinkKey.stored(in: directory)))
      #expect(ShareOpenHandoff.requestID(SystemLink.open(url).url) == nil)
      finishOpen = complete
    }, done: { outcome = $0 })
    #expect(store.contains(item.id))
    #expect(outcome == nil)
    let complete = try #require(finishOpen)
    if consumed { #expect(store.recordShareOpen(item.id)) }
    complete(succeeded)
    #expect(store.contains(item.id) == !consumed)
    #expect(outcome == (succeeded ? .opened : .queued))
  }
}

struct InboxAddTests {
  @Test func `a full Share Add queue leaves room for a Mac send and a fallback open`() {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    let url = "https://swift.org/"
    for _ in 0..<SystemStore.inboxCapacity {
      #expect(store.enqueue(SystemInboxItem(action: .add, url: url, title: "")))
    }
    #expect(!store.enqueue(SystemInboxItem(action: .add, url: url, title: "")))
    #expect(store.enqueue(SystemInboxItem(action: .send(to: SystemDevice(id: "mac", name: "Mac", kind: .mac)), url: url, title: "")))
    #expect(store.enqueue(SystemInboxItem(action: .open, url: url, title: "")))
  }

  @Test func `a page added to an iPhone Space is kept with its Space, and a hostile Space id is refused`() {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let store = SystemStore(directory: directory)
    let added = SystemInboxItem(action: .add, url: "https://swift.org/", title: "Swift", spaceId: "work")
    #expect(store.enqueue(added))
    #expect(store.pendingShareOpens().isEmpty)
    #expect(store.pendingShareAdds() == [added])
    #expect(store.pendingShareAdds() == [added])
    #expect(store.contains(added.id))
    #expect(store.acknowledgeShareAdd(added.id))
    #expect(store.acknowledgeShareAdd(added.id))
    #expect(!store.contains(added.id))
    #expect(!store.hasPendingSends)
    #expect(!store.enqueue(SystemInboxItem(action: .add, url: "https://swift.org/", title: "", spaceId: "../x")))
    #expect(!store.enqueue(SystemInboxItem(action: .add, url: "javascript:alert(1)", title: "")))
  }
}
