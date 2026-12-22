import ArdiaCoreKit
import ArdiaDesign
import ArdiaShell
@testable import ArdiaRuntime
@testable import ArdiaWeb
import Foundation
import Testing
import UIKit
import WebKit

@Suite("Clear Data on Exit", .timeLimit(.minutes(1)))
struct ClearOnLeavingTests {
  final class Rest {
    var runs = 0
    var succeeds = true
    var midway: () -> Void = {}

    func forget() async -> Bool {
      runs += 1
      midway()
      return succeeds
    }
  }

  final class HeldWork: BackgroundWork {
    var work: [() async -> Void] = []
    func run(named name: String, _ work: @escaping () async -> Void) { self.work.append(work) }
    func finish() async {
      while !work.isEmpty { await work.removeFirst()() }
    }
  }

  static func turn(_ runtime: CoreRuntime, on: Bool) throws {
    try #require(runtime.client).settings.set(key: .clearDataOnExit, value: .bool(on))
  }

  static func isPending(_ runtime: CoreRuntime) -> Bool {
    runtime.client?.settings.get(key: .clearDataOnExitPending) == .bool(true)
  }

  static func browse(_ runtime: CoreRuntime) async throws {
    let opened = try runtime.apply(.open(url: "https://example.com/", isPrivate: false, fromAnotherApp: false), nowMs: 10)
    let tab = try #require(opened.selectedId)
    _ = try await runtime.commitNavigation(
      CoreNavigationCommit(
        tabId: tab, navigationId: 1, url: "https://example.com/", title: "Example", faviconUrl: nil, transition: .typed,
        canGoBack: false, canGoForward: false, committedMs: Date().unixMilliseconds))
  }

  static func visits(_ runtime: CoreRuntime) async throws -> Int {
    try await LiveLibrarySource(runtime: runtime, downloadsDirectory: nil, actions: .none).history(query: "").count
  }

  static func session(in directory: URL?) -> WebSession {
    WebSession(
      snapshots: TabSnapshotStore(directory: directory), downloads: DownloadCenter(directory: directory), sessions: SessionStateStore(directory: directory))
  }

  static func launch(_ scratch: Scratch, rest: Rest) async -> CoreRuntime {
    let runtime = CoreRuntime(
      flushDelay: .milliseconds(5), rulesCacheFile: scratch.rulesCache, forgetsStoredBrowsing: { await rest.forget() })
    rest.midway = { [weak runtime] in
      #expect(runtime?.isOpening == true)
      #expect(runtime?.tabsSnapshot().tabs.isEmpty == true)
    }
    _ = await runtime.open(paths: scratch.paths)
    return runtime
  }

  @Test("A session iOS ended is cleared at the next launch, before any tab can be shown")
  func killed() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let rest = Rest()
    let first = await Self.launch(scratch, rest: rest)
    try Self.turn(first, on: true)
    try await Self.browse(first)
    await first.close()
    #expect(rest.runs == 0)

    let second = await Self.launch(scratch, rest: rest)
    #expect(rest.runs == 1)
    #expect(second.tabsSnapshot().tabs.isEmpty)
    #expect(try await Self.visits(second) == 0)
    #expect(!Self.isPending(second))
    await second.close()
    let third = await Self.launch(scratch, rest: rest)
    #expect(rest.runs == 1)
    await third.close()
  }

  @Test("A clear that stops halfway is tried again by the next launch")
  func halfway() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let rest = Rest()
    let first = await Self.launch(scratch, rest: rest)
    try Self.turn(first, on: true)
    await first.close()
    rest.succeeds = false
    let second = await Self.launch(scratch, rest: rest)
    #expect(Self.isPending(second))
    await second.close()
    rest.succeeds = true
    let third = await Self.launch(scratch, rest: rest)
    #expect(rest.runs == 2)
    #expect(!Self.isPending(third))
    await third.close()
  }

  @Test("A clear that never answers doesn't keep Ardia from opening")
  func stuck() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let first = await Self.launch(scratch, rest: Rest())
    try Self.turn(first, on: true)
    try await Self.browse(first)
    await first.close()
    let second = CoreRuntime(
      rulesCacheFile: scratch.rulesCache,
      forgetsStoredBrowsing: {
        try? await Task.sleep(for: .seconds(600))
        return true
      }, longestLaunchClear: .milliseconds(20))
    let report = await second.open(paths: scratch.paths)
    #expect(report.phase == .open)
    #expect(second.tabsSnapshot().tabs.isEmpty)
    #expect(Self.isPending(second))
    await second.close()
  }

  @Test("Leaving closes the tabs at once and clears the rest in the background")
  func leaving() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let rest = Rest()
    let runtime = await Self.launch(scratch, rest: Rest())
    let model = AppModel(core: runtime)
    let work = HeldWork()
    let clearing = ClearOnLeaving(
      runtime: runtime, model: model, web: Self.session(in: nil), background: work,
      forgetsStoredBrowsing: { isCurrent in isCurrent() ? await rest.forget() : false })
    clearing.becameActive()
    try await Self.browse(runtime)
    clearing.left()
    #expect(work.work.isEmpty)
    #expect(runtime.tabsSnapshot().tabs.count == 1)

    try Self.turn(runtime, on: true)
    clearing.becameActive()
    clearing.left()
    #expect(model.tabs.tabs.isEmpty)
    #expect(Self.isPending(runtime))
    await work.finish()
    #expect(rest.runs == 1)
    #expect(try await Self.visits(runtime) == 0)
    #expect(!Self.isPending(runtime))

    clearing.becameActive()
    clearing.left()
    clearing.becameActive()
    try await Self.browse(runtime)
    await work.finish()
    #expect(runtime.tabsSnapshot().tabs.count == 1)
    #expect(try await Self.visits(runtime) == 1)
    #expect(rest.runs == 1)
    #expect(Self.isPending(runtime))
    await runtime.close()
  }

  @Test("Forgetting pages empties their files, including one still being written, and leaves other files alone")
  func pageFiles() async throws {
    let scratch = try Scratch()
    defer { scratch.remove() }
    let web = Self.session(in: scratch.root)
    let kept = scratch.root.appending(path: "report.pdf")
    try Data("kept".utf8).write(to: kept)
    let picture = UIGraphicsImageRenderer(size: CGSize(width: 600, height: 900)).image { $0.fill(CGRect(x: 0, y: 0, width: 600, height: 900)) }
    for index in 0..<8 {
      web.sessions.save(Data(repeating: 1, count: 200_000), for: "tab-\(index)")
      web.snapshots.store(picture, for: "tab-\(index)", isPrivate: false)
    }
    #expect(await web.forgetSession())
    let names = try FileManager.default.contentsOfDirectory(atPath: scratch.root.path(percentEncoded: false))
    #expect(names == ["report.pdf"])
    #expect(web.snapshots.image(for: "tab-0") == nil)
  }

  @Test("The app's own clear deletes the folder that holds visited sites' icons")
  func siteIcons() async throws {
    let folder = try #require(FaviconFiles.standardFolder())
    #expect(folder.lastPathComponent == "SiteIcons")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    try Data("icon".utf8).write(to: folder.appending(path: "visited"))
    _ = await LiveServices.forgetStoredBrowsing()
    #expect(!FileManager.default.fileExists(atPath: folder.path(percentEncoded: false)))
  }

  @Test("Night Shade forgets which sites were visited and keeps the choices made for them")
  func visitedHosts() throws {
    let name = "clear-on-exit-\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: name))
    defer { defaults.removePersistentDomain(forName: name) }
    let sites = SiteStore(defaults: defaults)
    let shade = NightShadeController(sites: sites, globalMode: { .automatic }, webViews: { [] }, defaults: defaults)
    sites.setNightShade(.always, for: "chosen.example", isPrivate: false)
    shade.recordTone(host: "visited.example", isPrivate: false, dark: true)
    shade.forgetTones()
    #expect(!shade.knownDark(for: "visited.example", isPrivate: false))
    #expect(defaults.dictionary(forKey: NightShadeController.darkHostsKey) == nil)
    #expect(shade.mode(for: "chosen.example", isPrivate: false) == .always)
  }
}
