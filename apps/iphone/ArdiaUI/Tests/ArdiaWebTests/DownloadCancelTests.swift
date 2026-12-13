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
}
#endif
