#if canImport(WebKit)
import ArdiaSystem
import Foundation
import Testing
import WebKit
@testable import ArdiaWeb

@Suite struct DownloadCancelTests {
  @Test func `a Live Activity cancel reaches the running download even when it arrives before the app is ready`() async throws {
    let folder = FileManager.default.temporaryDirectory.appending(path: "ardia-cancel-\(UUID().uuidString)", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    let source = folder.appending(path: "source.bin")
    try Data(count: 64 * 1024).write(to: source)
    let center = DownloadCenter(directory: folder.appending(path: "Downloads", directoryHint: .isDirectory))
    let links = SystemLinkCenter()
    let download = await WKWebView().startDownload(using: URLRequest(url: source))
    center.track(download, isPrivate: false)
    let id = try #require(center.items.first?.id)
    links.cancelDownload(id)
    #expect(center.items.first?.phase == .running)
    center.acceptCancels(from: links)
    #expect(center.items.first?.phase == .failed(.cancelled))
    #expect(center.running.isEmpty)
  }

  @Test func `an Incognito download stays out of Downloads and is deleted when the private session ends`() async throws {
    let folder = FileManager.default.temporaryDirectory.appending(path: "ardia-private-\(UUID().uuidString)", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    let source = folder.appending(path: "report.pdf")
    try Data(count: 4 * 1024).write(to: source)
    let downloads = folder.appending(path: "Downloads", directoryHint: .isDirectory)
    let privateRoot = folder.appending(path: "Private", directoryHint: .isDirectory)
    let leftover = privateRoot.appending(path: "crashed-session/old.pdf")
    try FileManager.default.createDirectory(at: leftover.deletingLastPathComponent(), withIntermediateDirectories: true)
    try Data(count: 8).write(to: leftover)
    let center = DownloadCenter(directory: downloads, privateRoot: privateRoot)
    await center.waitForCleanup()
    #expect(!FileManager.default.fileExists(atPath: leftover.path(percentEncoded: false)))
    #expect((try? FileManager.default.contentsOfDirectory(atPath: DownloadCenter.privateTrashDirectory(for: privateRoot).path(percentEncoded: false))) ?? [] == [])
    let download = await WKWebView().startDownload(using: URLRequest(url: source))
    center.track(download, isPrivate: true)
    let privateID = try #require(center.items.first?.id)
    let response = URLResponse(url: source, mimeType: "application/pdf", expectedContentLength: 4096, textEncodingName: nil)
    let target = try #require(await center.download(download, decideDestinationUsing: response, suggestedFilename: "report.pdf"))
    try Data(count: 4096).write(to: target)
    center.downloadDidFinish(download)
    guard case .finished(let file) = center.items.first?.phase else {
      Issue.record("the download did not finish: \(String(describing: center.items.first?.phase))")
      return
    }
    #expect(file.path(percentEncoded: false).hasPrefix(privateRoot.path(percentEncoded: false)))
    #expect(FileManager.default.fileExists(atPath: file.path(percentEncoded: false)))
    #expect(center.finishedFile(for: privateID) == file.resolvingSymlinksInPath().standardizedFileURL)
    #expect(center.finishedFile(for: privateID, allowPrivate: false) == nil)
    #expect(center.items.first?.finishedAt != nil)
    #expect((try? FileManager.default.contentsOfDirectory(atPath: downloads.path(percentEncoded: false))) ?? [] == [])
    center.forgetPrivate()
    await center.waitForCleanup()
    #expect(center.items.isEmpty)
    #expect(center.finishedFile(for: privateID) == nil)
    #expect(!FileManager.default.fileExists(atPath: file.path(percentEncoded: false)))
    #expect((try? FileManager.default.contentsOfDirectory(atPath: DownloadCenter.privateTrashDirectory(for: privateRoot).path(percentEncoded: false))) ?? [] == [])
  }

  @Test func `a pre-existing discarded private folder is swept on the next launch`() async throws {
    let folder = FileManager.default.temporaryDirectory.appending(path: "ardia-private-trash-\(UUID().uuidString)", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    let downloads = folder.appending(path: "Downloads", directoryHint: .isDirectory)
    let privateRoot = folder.appending(path: "Private", directoryHint: .isDirectory)
    let trash = DownloadCenter.privateTrashDirectory(for: privateRoot)
    let stranded = trash.appending(path: "interrupted-launch/crashed-session/secret.pdf")
    try FileManager.default.createDirectory(at: stranded.deletingLastPathComponent(), withIntermediateDirectories: true)
    try Data(count: 16).write(to: stranded)
    let center = DownloadCenter(directory: downloads, privateRoot: privateRoot)
    await center.waitForCleanup()
    #expect(!FileManager.default.fileExists(atPath: stranded.path(percentEncoded: false)))
    #expect((try? FileManager.default.contentsOfDirectory(atPath: trash.path(percentEncoded: false))) ?? [] == [])
  }

  @Test func `removing a private download deletes its file while keeping normal downloads untouched`() async throws {
    let folder = FileManager.default.temporaryDirectory.appending(path: "ardia-private-remove-\(UUID().uuidString)", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    let source = folder.appending(path: "notes.txt")
    try Data(count: 512).write(to: source)
    let downloads = folder.appending(path: "Downloads", directoryHint: .isDirectory)
    let privateRoot = folder.appending(path: "Private", directoryHint: .isDirectory)
    let center = DownloadCenter(directory: downloads, privateRoot: privateRoot)
    let webView = WKWebView()
    let normal = await webView.startDownload(using: URLRequest(url: source))
    let incognito = await webView.startDownload(using: URLRequest(url: source))
    center.track(normal, isPrivate: false)
    center.track(incognito, isPrivate: true)
    let normalID = try #require(center.items.first(where: { !$0.isPrivate })?.id)
    let privateID = try #require(center.items.first(where: \.isPrivate)?.id)
    let response = URLResponse(url: source, mimeType: "text/plain", expectedContentLength: 512, textEncodingName: nil)
    let normalTarget = try #require(await center.download(normal, decideDestinationUsing: response, suggestedFilename: "notes.txt"))
    let privateTarget = try #require(await center.download(incognito, decideDestinationUsing: response, suggestedFilename: "secret.txt"))
    try Data(count: 512).write(to: normalTarget)
    try Data(count: 512).write(to: privateTarget)
    center.downloadDidFinish(normal)
    center.downloadDidFinish(incognito)
    #expect(center.finishedFile(for: privateID) == privateTarget.resolvingSymlinksInPath().standardizedFileURL)
    #expect(center.finishedFile(for: normalID, allowPrivate: false) == normalTarget.resolvingSymlinksInPath().standardizedFileURL)
    let removed = center.removePrivate(ids: [privateID.uuidString.lowercased(), normalID.uuidString.lowercased()])
    await center.waitForCleanup()
    #expect(removed == [privateID.uuidString.lowercased()])
    #expect(center.items.map(\.id) == [normalID])
    #expect(center.finishedFile(for: privateID) == nil)
    #expect(!FileManager.default.fileExists(atPath: privateTarget.path(percentEncoded: false)))
    #expect((try? FileManager.default.contentsOfDirectory(atPath: DownloadCenter.privateTrashDirectory(for: privateRoot).path(percentEncoded: false))) ?? [] == [])
    #expect(FileManager.default.fileExists(atPath: normalTarget.path(percentEncoded: false)))
    #expect(center.finishedFile(for: normalID, allowPrivate: false) == normalTarget.resolvingSymlinksInPath().standardizedFileURL)
  }

  @Test func `a failed or cancelled private download exposes its http source for retry until forgotten`() async throws {
    let folder = FileManager.default.temporaryDirectory.appending(path: "ardia-private-retry-\(UUID().uuidString)", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    let source = folder.appending(path: "report.pdf")
    try Data(count: 512).write(to: source)
    let downloads = folder.appending(path: "Downloads", directoryHint: .isDirectory)
    let privateRoot = folder.appending(path: "Private", directoryHint: .isDirectory)
    let center = DownloadCenter(directory: downloads, privateRoot: privateRoot)
    let webView = WKWebView()
    let download = await webView.startDownload(using: URLRequest(url: source))
    center.track(download, isPrivate: true)
    let id = try #require(center.items.first?.id)
    let remote = try #require(URL(string: "https://downloads.example/report.pdf"))
    let response = URLResponse(url: remote, mimeType: "application/pdf", expectedContentLength: 512, textEncodingName: nil)
    _ = await center.download(download, decideDestinationUsing: response, suggestedFilename: "report.pdf")
    #expect(center.retryURL(for: id.uuidString.lowercased()) == nil)
    center.download(download, didFailWithError: URLError(.notConnectedToInternet), resumeData: nil)
    #expect(center.retryURL(for: id.uuidString.lowercased()) == remote)
    center.forgetPrivate()
    await center.waitForCleanup()
    #expect(center.retryURL(for: id.uuidString.lowercased()) == nil)
  }

  @Test func `a normal download lands in Downloads and outlives the end of Incognito`() async throws {
    let folder = FileManager.default.temporaryDirectory.appending(path: "ardia-normal-\(UUID().uuidString)", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    let source = folder.appending(path: "notes.txt")
    try Data(count: 512).write(to: source)
    let downloads = folder.appending(path: "Downloads", directoryHint: .isDirectory)
    let privateRoot = folder.appending(path: "Private", directoryHint: .isDirectory)
    let center = DownloadCenter(directory: downloads, privateRoot: privateRoot)
    let webView = WKWebView()
    let normal = await webView.startDownload(using: URLRequest(url: source))
    let incognito = await webView.startDownload(using: URLRequest(url: source))
    center.track(normal, isPrivate: false)
    center.track(incognito, isPrivate: true)
    let response = URLResponse(url: source, mimeType: "text/plain", expectedContentLength: 512, textEncodingName: nil)
    let target = try #require(await center.download(normal, decideDestinationUsing: response, suggestedFilename: "notes.txt"))
    #expect(target.deletingLastPathComponent().standardizedFileURL == downloads.standardizedFileURL)
    try Data(count: 512).write(to: target)
    center.forgetPrivate()
    #expect(await center.download(incognito, decideDestinationUsing: response, suggestedFilename: "notes.txt") == nil)
    center.downloadDidFinish(normal)
    #expect(center.items.count == 1)
    #expect(center.items.first?.phase == .finished(target))
    #expect(FileManager.default.fileExists(atPath: target.path(percentEncoded: false)))
  }

  @Test func `removing or forgetting a running private download notifies observers of cancellation before dropping it`() async throws {
    let folder = FileManager.default.temporaryDirectory.appending(path: "ardia-private-cancel-observer-\(UUID().uuidString)", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    let source = folder.appending(path: "stream.bin")
    try Data(count: 64 * 1024).write(to: source)
    let downloads = folder.appending(path: "Downloads", directoryHint: .isDirectory)
    let privateRoot = folder.appending(path: "Private", directoryHint: .isDirectory)
    let center = DownloadCenter(directory: downloads, privateRoot: privateRoot)
    let observer = RecordingDownloadObserver()
    center.observer = observer
    let webView = WKWebView()
    let first = await webView.startDownload(using: URLRequest(url: source))
    let second = await webView.startDownload(using: URLRequest(url: source))
    center.track(first, isPrivate: true)
    center.track(second, isPrivate: true)
    let firstID = try #require(center.items.first?.id)
    let secondID = try #require(center.items.last?.id)

    let removed = center.removePrivate(ids: [firstID.uuidString.lowercased()])
    #expect(removed == [firstID.uuidString.lowercased()])
    #expect(observer.events.contains { $0.id == firstID && $0.phase == .failed(.cancelled) })
    #expect(center.items.map(\.id) == [secondID])

    center.forgetPrivate()
    await center.waitForCleanup()
    #expect(observer.events.contains { $0.id == secondID && $0.phase == .failed(.cancelled) })
    #expect(center.items.isEmpty)
    #expect(center.unseenFailures == 0)
  }
}

private final class RecordingDownloadObserver: DownloadObserving {
  var events: [DownloadCenter.Item] = []

  func downloadChanged(_ item: DownloadCenter.Item) {
    events.append(item)
  }
}
#endif
