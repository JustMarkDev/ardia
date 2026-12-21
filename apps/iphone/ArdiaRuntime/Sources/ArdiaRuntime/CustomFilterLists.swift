import ArdiaSettings
import ArdiaShell
import Foundation
import Observation

nonisolated struct CustomListEntry: Codable, Hashable, Sendable {
  var id: String
  var url: URL
  var title: String
}

nonisolated enum FilterListDownload {
  static let timeout: TimeInterval = 60

  @concurrent
  static func fetch(_ url: URL) async throws -> Data {
    guard url.scheme?.lowercased() == "https" else { throw FilterListRefusal.invalidAddress }
    let configuration = URLSessionConfiguration.ephemeral
    configuration.timeoutIntervalForRequest = timeout
    configuration.timeoutIntervalForResource = timeout * 2
    configuration.httpShouldSetCookies = false
    configuration.httpCookieAcceptPolicy = .never
    configuration.urlCache = nil
    configuration.requestCachePolicy = .reloadIgnoringLocalCacheData
    let session = URLSession(configuration: configuration, delegate: HTTPSOnlyRedirects(), delegateQueue: nil)
    defer { session.finishTasksAndInvalidate() }
    var request = URLRequest(url: url)
    request.httpShouldHandleCookies = false
    let (bytes, response) = try await session.bytes(for: request)
    guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode), http.url?.scheme?.lowercased() == "https" else {
      throw FilterListRefusal.unreachable
    }
    if http.expectedContentLength > Int64(CustomFilterList.largestText) { throw FilterListRefusal.tooLarge }
    var data = Data()
    data.reserveCapacity(Int(min(max(http.expectedContentLength, 0), 1 << 20)))
    for try await byte in bytes {
      data.append(byte)
      if data.count > CustomFilterList.largestText { throw FilterListRefusal.tooLarge }
    }
    return data
  }
}

nonisolated final class HTTPSOnlyRedirects: NSObject, URLSessionTaskDelegate {
  func urlSession(
    _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
    completionHandler: @escaping @Sendable (URLRequest?) -> Void
  ) {
    completionHandler(request.url?.scheme?.lowercased() == "https" ? request : nil)
  }
}

@Observable
public final class CustomFilterLists {
  static let defaultsKey = "filters.custom"

  private(set) var entries: [CustomListEntry]
  private(set) var ruleTexts: [String: String] = [:]
  private(set) var updated: [String: Date] = [:]
  private(set) var failures: [String: FilterListRefusal] = [:]
  private(set) var downloading: Set<String> = []

  @ObservationIgnored private let directory: URL?
  @ObservationIgnored private let legacyDirectory: URL?
  @ObservationIgnored private let defaults: UserDefaults
  @ObservationIgnored private let download: @Sendable (URL) async throws -> Data
  @ObservationIgnored private var loadTask: Task<Void, Never>?

  init(
    directory: URL?,
    legacyDirectory: URL? = nil,
    defaults: UserDefaults = UserDefaults(suiteName: SiteStore.suiteName) ?? .standard,
    download: @escaping @Sendable (URL) async throws -> Data = { try await FilterListDownload.fetch($0) }
  ) {
    self.directory = directory
    self.legacyDirectory = legacyDirectory
    self.defaults = defaults
    self.download = download
    let stored = defaults.data(forKey: Self.defaultsKey).flatMap { try? JSONDecoder().decode([CustomListEntry].self, from: $0) } ?? []
    var seen: Set<String> = []
    entries = stored.filter { entry in
      guard case .success(let url) = CustomFilterList.address(entry.url.absoluteString), CustomFilterList.id(for: url) == entry.id else { return false }
      return seen.insert(entry.id).inserted
    }.prefix(CustomFilterList.mostLists).map(\.self)
  }

  public static func standard() -> CustomFilterLists {
    let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
    let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first
    return CustomFilterLists(
      directory: support?.appending(path: "FilterLists", directoryHint: .isDirectory),
      legacyDirectory: caches?.appending(path: "Blocking/Filters/Lists", directoryHint: .isDirectory)
    )
  }

  var ids: [String] { entries.map(\.id) }

  func load() async {
    if let loadTask {
      await loadTask.value
      return
    }
    let task = Task { @MainActor in
      let ids = self.entries.map(\.id)
      let read = await Self.read(ids, directory: self.directory, legacy: self.legacyDirectory)
      for (id, file) in read where self.entries.contains(where: { $0.id == id }) {
        if self.ruleTexts[id] == nil {
          self.ruleTexts[id] = file.text
          self.updated[id] = file.modified
        }
      }
    }
    loadTask = task
    await task.value
  }

  func add(_ address: String, known: Set<String>) async -> Result<String, FilterListRefusal> {
    let url: URL
    switch CustomFilterList.address(address) {
    case .success(let valid): url = valid
    case .failure(let refusal): return .failure(refusal)
    }
    let id = CustomFilterList.id(for: url)
    guard !known.contains(id), !entries.contains(where: { $0.id == id || $0.url == url }), !downloading.contains(id) else { return .failure(.alreadyAdded) }
    guard entries.count < CustomFilterList.mostLists else { return .failure(.tooMany) }
    downloading.insert(id)
    defer { downloading.remove(id) }
    let text: String
    do {
      text = try await fetchText(url)
    } catch {
      return .failure(CustomFilterList.refusal(for: error))
    }
    guard !entries.contains(where: { $0.id == id }) else { return .failure(.alreadyAdded) }
    guard await Self.write(text, id: id, directory: directory) else { return .failure(.couldNotSave) }
    entries.append(CustomListEntry(id: id, url: url, title: CustomFilterList.title(in: text, fallback: url)))
    ruleTexts[id] = text
    updated[id] = .now
    failures[id] = nil
    save()
    return .success(id)
  }

  func remove(_ id: String) {
    guard entries.contains(where: { $0.id == id }) else { return }
    entries.removeAll { $0.id == id }
    ruleTexts[id] = nil
    updated[id] = nil
    failures[id] = nil
    save()
    let directory = directory
    Task { await Self.delete([id], directory: directory) }
  }

  func removeAll() {
    let ids = ids
    guard !ids.isEmpty else { return }
    entries = []
    ruleTexts = [:]
    updated = [:]
    failures = [:]
    save()
    let directory = directory
    Task { await Self.delete(ids, directory: directory) }
  }

  func refresh() async {
    await load()
    for entry in entries where !downloading.contains(entry.id) {
      downloading.insert(entry.id)
      defer { downloading.remove(entry.id) }
      do {
        let text = try await fetchText(entry.url)
        guard entries.contains(where: { $0.id == entry.id }) else { continue }
        if await Self.write(text, id: entry.id, directory: directory) {
          ruleTexts[entry.id] = text
          updated[entry.id] = .now
          failures[entry.id] = nil
        } else {
          failures[entry.id] = .couldNotSave
        }
      } catch {
        failures[entry.id] = CustomFilterList.refusal(for: error)
      }
    }
  }

  private func fetchText(_ url: URL) async throws -> String {
    let data = try await download(url)
    guard data.count <= CustomFilterList.largestText else { throw FilterListRefusal.tooLarge }
    guard let text = CustomFilterList.text(from: data), CustomFilterList.looksLikeFilterList(text) else { throw FilterListRefusal.notAFilterList }
    return text
  }

  private func save() {
    if let data = try? JSONEncoder().encode(entries) { defaults.set(data, forKey: Self.defaultsKey) }
  }

  nonisolated struct StoredText: Sendable {
    var text: String
    var modified: Date?
  }

  @concurrent
  nonisolated static func read(_ ids: [String], directory: URL?, legacy: URL?) async -> [String: StoredText] {
    var found: [String: StoredText] = [:]
    for id in ids {
      for base in [directory, legacy].compactMap(\.self) {
        let file = base.appending(path: id + ".txt")
        let attributes = try? FileManager.default.attributesOfItem(atPath: file.path(percentEncoded: false))
        guard let size = attributes?[.size] as? Int, size <= CustomFilterList.largestText,
          let data = try? Data(contentsOf: file), let text = CustomFilterList.text(from: data)
        else { continue }
        found[id] = StoredText(text: text, modified: attributes?[.modificationDate] as? Date)
        break
      }
    }
    return found
  }

  @concurrent
  nonisolated static func write(_ text: String, id: String, directory: URL?) async -> Bool {
    guard let directory else { return false }
    do {
      try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
      try Data(text.utf8).write(to: directory.appending(path: id + ".txt"), options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
      return true
    } catch {
      return false
    }
  }

  @concurrent
  nonisolated static func delete(_ ids: [String], directory: URL?) async {
    guard let directory else { return }
    for id in ids { try? FileManager.default.removeItem(at: directory.appending(path: id + ".txt")) }
  }
}
