import Foundation
import SwiftUI
import Synchronization
import Testing
@testable import ArdiaShell

final class FakeBackgroundTasks: BackgroundTaskHost {
  var begun: [String] = []
  var ended: [Int] = []
  var expirations: [Int: () -> Void] = [:]
  var refuses = false
  var expiresAtOnce = false

  func begin(named name: String, expiration: @escaping () -> Void) -> Int? {
    begun.append(name)
    if expiresAtOnce { expiration() }
    guard !refuses else { return nil }
    let token = begun.count
    expirations[token] = expiration
    return token
  }

  func end(_ token: Int) {
    ended.append(token)
  }

  func expireAll() {
    for expire in expirations.values { expire() }
  }
}

nonisolated final class Gate: Sendable {
  private let opened = Mutex<CheckedContinuation<Void, Never>?>(nil)
  private let isOpen = Mutex(false)

  func wait() async {
    await withCheckedContinuation { continuation in
      let alreadyOpen = isOpen.withLock { $0 }
      if alreadyOpen {
        continuation.resume()
      } else {
        opened.withLock { $0 = continuation }
      }
    }
  }

  func open() {
    isOpen.withLock { $0 = true }
    opened.withLock { continuation in
      continuation?.resume()
      continuation = nil
    }
  }
}

nonisolated final class Flags: Sendable {
  private let state = Mutex<[String]>([])

  var all: [String] { state.withLock { $0 } }

  func add(_ flag: String) {
    state.withLock { $0.append(flag) }
  }
}

struct BackgroundLifecycleTests {
  func settle(until done: () -> Bool) async {
    for _ in 0..<2000 where !done() { await Task.yield() }
  }

  @Test func `finished work ends its background task once`() async {
    let host = FakeBackgroundTasks()
    let work = ExpiringBackgroundWork(host: host)
    let flags = Flags()
    work.run(named: "ardia.checkpoint") { flags.add("ran") }
    await settle { !host.ended.isEmpty }
    #expect(host.begun == ["ardia.checkpoint"])
    #expect(host.ended == [1])
    #expect(flags.all == ["ran"])
    host.expireAll()
    #expect(host.ended == [1])
  }

  @Test func `expiration cancels the work and ends the task before it finishes`() async {
    let host = FakeBackgroundTasks()
    let gate = Gate()
    let flags = Flags()
    ExpiringBackgroundWork(host: host).run(named: "ardia.inbox") {
      await gate.wait()
      flags.add(Task.isCancelled ? "cancelled" : "finished")
    }
    await Task.yield()
    host.expireAll()
    #expect(host.ended == [1])
    gate.open()
    await settle { !flags.all.isEmpty }
    #expect(flags.all == ["cancelled"])
    #expect(host.ended == [1])
  }

  @Test func `work that expires before it starts never runs`() async {
    let host = FakeBackgroundTasks()
    host.expiresAtOnce = true
    let flags = Flags()
    ExpiringBackgroundWork(host: host).run(named: "ardia.checkpoint") { flags.add("ran") }
    for _ in 0..<50 { await Task.yield() }
    #expect(flags.all.isEmpty)
    #expect(host.ended == [1])
  }

  @Test func `work still runs when the system grants no background time`() async {
    let host = FakeBackgroundTasks()
    host.refuses = true
    let flags = Flags()
    ExpiringBackgroundWork(host: host).run(named: "ardia.checkpoint") { flags.add("ran") }
    await settle { !flags.all.isEmpty }
    #expect(flags.all == ["ran"])
    #expect(host.ended.isEmpty)
  }

  @Test func `backgrounding checkpoints the core inside a background task`() async {
    let host = FakeBackgroundTasks()
    let core = PreviewCoreServices.demo()
    let model = AppModel(core: core, background: ExpiringBackgroundWork(host: host), toastClock: ManualClock())
    model.scenePhaseChanged(.active)
    model.scenePhaseChanged(.background)
    await settle { !host.ended.isEmpty }
    #expect(host.begun == ["ardia.checkpoint"])
    #expect(core.checkpointCount == 1)
    #expect(host.ended == [1])
  }

  @Test func `locking the device checkpoints too`() async {
    let host = FakeBackgroundTasks()
    let core = PreviewCoreServices.demo()
    let model = AppModel(core: core, background: ExpiringBackgroundWork(host: host), toastClock: ManualClock())
    model.protectedDataWillBecomeUnavailable()
    await settle { !host.ended.isEmpty }
    #expect(host.begun == ["ardia.checkpoint.locking"])
    #expect(core.checkpointCount == 1)
  }

  @Test func `a checkpoint into a closed core warns once and still ends the task`() async {
    let host = FakeBackgroundTasks()
    let core = PreviewCoreServices.demo()
    await core.close()
    let model = AppModel(core: core, background: ExpiringBackgroundWork(host: host), toastClock: ManualClock())
    model.scenePhaseChanged(.background)
    await settle { !host.ended.isEmpty }
    #expect(model.toasts.current?.key == "unsaved")
    #expect(host.ended == [1])
  }

  @Test func `memory warnings trim the core every time, in any phase`() {
    let core = PreviewCoreServices.demo()
    let model = AppModel(core: core, toastClock: ManualClock())
    model.didReceiveMemoryWarning()
    model.scenePhaseChanged(.background)
    model.didReceiveMemoryWarning()
    #expect(model.memoryWarnings == 2)
    #expect(core.trimCount == 2)
    #expect(model.tabs.tabs.count == 2)
    #expect(model.shell.surface == .start)
  }

  @Test func `a memory warning keeps the open page and any sheet`() {
    let core = PreviewCoreServices.demo()
    let model = AppModel(core: core, toastClock: ManualClock())
    model.selectTab(id: "demo-2")
    model.send(.present(.archive))
    model.didReceiveMemoryWarning()
    #expect(model.selectedTab?.id == "demo-2")
    #expect(model.shell.surface == .browsing)
    #expect(model.shell.sheet == .archive)
  }

  @Test func `a background refresh flushes after its work and completes once`() async {
    let flags = Flags()
    let (done, finished) = AsyncStream.makeStream(of: Bool.self)
    BackgroundRefreshRun.start(
      work: {
        flags.add("work")
        return true
      },
      flush: { flags.add("flush") },
      cancel: { flags.add("cancel") },
      complete: { success in
        flags.add("complete \(success)")
        finished.yield(success)
      }
    )
    var results: [Bool] = []
    for await success in done {
      results.append(success)
      break
    }
    #expect(results == [true])
    #expect(flags.all == ["work", "flush", "complete true"])
  }

  @Test func `an expiring background refresh cancels, skips the flush and completes once as failed`() async {
    let flags = Flags()
    let gate = Gate()
    let completions = Mutex<[Bool]>([])
    let run = BackgroundRefreshRun.start(
      work: {
        await gate.wait()
        flags.add(Task.isCancelled ? "work cancelled" : "work finished")
        return true
      },
      flush: { flags.add("flush") },
      cancel: { flags.add("cancel") },
      complete: { success in completions.withLock { $0.append(success) } }
    )
    await Task.yield()
    run.expire()
    run.expire()
    #expect(run.isCompleted)
    #expect(completions.withLock { $0 } == [false])
    gate.open()
    await settle { flags.all.contains("work cancelled") }
    for _ in 0..<50 { await Task.yield() }
    #expect(flags.all == ["cancel", "work cancelled"])
    #expect(completions.withLock { $0 } == [false])
  }

  @Test func `a background refresh whose work didn't sync reports failure after flushing`() async {
    let flags = Flags()
    let (done, finished) = AsyncStream.makeStream(of: Bool.self)
    BackgroundRefreshRun.start(
      work: {
        flags.add("work")
        return false
      },
      flush: { flags.add("flush") },
      cancel: { flags.add("cancel") },
      complete: { success in
        flags.add("complete \(success)")
        finished.yield(success)
      }
    )
    var results: [Bool] = []
    for await success in done {
      results.append(success)
      break
    }
    #expect(results == [false])
    #expect(flags.all == ["work", "flush", "complete false"])
  }
}
