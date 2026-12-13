import Foundation
import Observation

@Observable
public final class ShareSheetModel {
  public enum Phase: Hashable, Sendable {
    case loading
    case ready
  }

  public enum Status: Hashable, Sendable {
    case notPaired
    case macOffline
    case noNetwork
  }

  public enum Row: Hashable, Sendable {
    case space(String)
    case mac(String)
    case phone
    case open
  }

  public static let dismissDelay: Duration = .milliseconds(600)

  public private(set) var phase: Phase = .loading
  public private(set) var item = SharedItem.loading
  public private(set) var snapshot = SystemSnapshot.empty
  public private(set) var recents = ShareRecents()
  public private(set) var macs: [SystemMac] = []
  public private(set) var done: Row?
  public private(set) var completions = 0
  public private(set) var failures = 0
  public private(set) var saveNote: ShareNote?
  public private(set) var isOffline = false
  public private(set) var opensLater = false
  public var macId: String?
  public var query = ""

  @ObservationIgnored private let outbox: any OutboxWriter
  @ObservationIgnored private let recentsStore: any ShareRecentsStore
  @ObservationIgnored private let open: (URL) async -> Bool
  @ObservationIgnored private let finish: () -> Void
  @ObservationIgnored public let cancel: () -> Void
  @ObservationIgnored private let signal: () -> Void
  @ObservationIgnored private let nowMs: () -> Int64
  @ObservationIgnored private let dismissDelay: Duration

  public init(
    outbox: any OutboxWriter,
    recentsStore: any ShareRecentsStore = NoShareRecents(),
    open: @escaping (URL) async -> Bool,
    finish: @escaping () -> Void,
    cancel: @escaping () -> Void,
    signal: @escaping () -> Void = OutboxSignal.post,
    nowMs: @escaping () -> Int64 = { Int64(Date().timeIntervalSince1970 * 1000) },
    dismissDelay: Duration = ShareSheetModel.dismissDelay
  ) {
    self.outbox = outbox
    self.recentsStore = recentsStore
    self.open = open
    self.finish = finish
    self.cancel = cancel
    self.signal = signal
    self.nowMs = nowMs
    self.dismissDelay = dismissDelay
  }

  public func show(_ item: SharedItem, snapshot: SystemSnapshot) {
    self.item = item
    self.snapshot = snapshot
    recents = recentsStore.load()
    macs = ShareTargets.macs(in: snapshot)
    macId = ShareTargets.preferredMac(in: macs, recents: recents)?.id
    phase = .ready
  }

  public func setOffline(_ offline: Bool) {
    isOffline = offline
  }

  public var mac: SystemMac? { macs.first { $0.id == macId } }

  public var spaces: [SystemSpace] {
    guard let mac else { return [] }
    return ShareTargets.spaces(for: mac, in: snapshot, recents: recents)
  }

  public var visibleSpaces: [SystemSpace] { ShareTargets.filter(spaces, query: query) }

  public var isSearchable: Bool { spaces.count > ShareTargets.searchThreshold }

  public var phoneSpaces: [SystemSpace] { snapshot.isSyncEnabled ? snapshot.spaces : [] }

  public var status: Status? {
    guard item.link != nil else { return nil }
    if macs.isEmpty { return .notPaired }
    if isOffline { return .noNetwork }
    if let mac, ShareTargets.isOffline(mac, nowMs: nowMs()) { return .macOffline }
    return nil
  }

  public var isFinished: Bool { done != nil }

  public var title: ShareTitle {
    guard item.link != nil else { return .app }
    guard phase == .ready, let mac else { return .anyMac }
    return .mac(ShareTargets.titleName(mac.name))
  }

  public func choose(_ link: CheckedLink) {
    guard !isFinished else { return }
    item = item.choosing(link)
  }

  public func send(to space: SystemSpace?) {
    guard !isFinished, let mac, let request = ShareOutboxPlan.send(item, to: mac, space: space) else { return }
    let at = nowMs()
    let key = ShareRecents.key(url: request.url, macId: mac.id, spaceId: space?.id)
    let isRepeat = recents.isRepeat(key, nowMs: at)
    if !isRepeat {
      guard write(request) else { return fail() }
      signal()
    }
    let lastSend = recents.lastSend
    recents = recents.noting(spaceId: space?.id, macId: mac.id, key: key, atMs: at)
    if isRepeat { recents.lastSend = lastSend }
    recentsStore.save(recents)
    complete(space.map { .space($0.id) } ?? .mac(mac.id))
  }

  public func addToPhone(_ space: SystemSpace?) {
    guard !isFinished, let request = ShareOutboxPlan.add(item, space: space) else { return }
    guard write(request) else { return fail() }
    signal()
    complete(.phone)
  }

  public func openInArdia() async {
    guard !isFinished, let link = item.link, let request = ShareOutboxPlan.open(item) else { return }
    done = .open
    if let url = SystemLink.open(url: link.url).url(), await open(url) {
      finish()
      return
    }
    if write(request) {
      signal()
      opensLater = true
      complete(.open)
    } else {
      done = nil
      fail()
    }
  }

  private var lastFailure: OutboxFailure?

  private func write(_ request: OutboxRequest) -> Bool {
    do {
      try outbox.enqueue(request)
      lastFailure = nil
      return true
    } catch {
      lastFailure = error
      return false
    }
  }

  private func complete(_ row: Row) {
    saveNote = nil
    done = row
    completions += 1
    let delay = dismissDelay
    Task { [finish] in
      try? await Task.sleep(for: delay)
      finish()
    }
  }

  private func fail() {
    saveNote = ShareNote(failure: lastFailure)
    failures += 1
  }
}
