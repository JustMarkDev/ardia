import Foundation

nonisolated public struct DownloadSection: Identifiable, Hashable, Sendable {
  public enum Kind: String, Hashable, Sendable {
    case inProgress
    case failed
    case downloaded

    public var title: String {
      switch self {
      case .inProgress: "In Progress"
      case .failed: "Failed"
      case .downloaded: "Downloaded"
      }
    }
  }

  public let kind: Kind
  public let title: String?
  public let items: [DownloadItem]

  public var id: String { kind.rawValue }

  public static func group(_ items: [DownloadItem]) -> [DownloadSection] {
    let running = items.filter { $0.state == .running || $0.state == .waiting }.sorted { $0.startedAt > $1.startedAt }
    let failed = items.filter { $0.state == .failed }.sorted { $0.startedAt > $1.startedAt }
    let done = items.filter { $0.state == .finished }.sorted { ($0.finishedAt ?? $0.startedAt) > ($1.finishedAt ?? $1.startedAt) }
    let groups: [(Kind, [DownloadItem])] = [(.inProgress, running), (.failed, failed), (.downloaded, done)].filter { !$0.1.isEmpty }
    let titled = groups.count > 1
    return groups.map { kind, items in
      DownloadSection(kind: kind, title: kind == .inProgress || titled ? kind.title : nil, items: items)
    }
  }
}

nonisolated public enum DownloadText {
  public static func detail(_ item: DownloadItem, locale: Locale = .current) -> String {
    let style = ByteCountFormatStyle(style: .file, locale: locale)
    switch item.state {
    case .waiting:
      return "Waiting"
    case .running:
      guard let expected = item.expectedBytes, expected > 0 else {
        return item.receivedBytes > 0 ? "\(item.receivedBytes.formatted(style)) so far" : "Downloading…"
      }
      let percent = Int((Double(item.receivedBytes) / Double(expected) * 100).rounded(.down))
      return "\(min(max(percent, 0), 100))% · \(item.receivedBytes.formatted(style)) of \(expected.formatted(style))"
    case .failed:
      let reason = item.failure?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
      return reason.isEmpty ? "Couldn’t download" : reason
    case .finished:
      let size = (item.expectedBytes ?? item.receivedBytes).formatted(style)
      let date = item.finishedAt ?? item.startedAt
      let day = date.formatted(Date.FormatStyle(locale: locale).month(.abbreviated).day().year())
      let time = date.formatted(Date.FormatStyle(locale: locale).hour().minute())
      return "\(size) · \(day) at \(time)"
    }
  }

  public static func progress(_ item: DownloadItem) -> Double? {
    guard item.state == .running, let expected = item.expectedBytes, expected > 0 else { return nil }
    return min(max(Double(item.receivedBytes) / Double(expected), 0), 1)
  }

  public static func symbol(_ item: DownloadItem) -> String {
    let mime = item.mimeType?.lowercased() ?? ""
    let ext = (item.fileName as NSString).pathExtension.lowercased()
    if mime.hasPrefix("image/") || ["png", "jpg", "jpeg", "gif", "heic", "webp"].contains(ext) { return "photo" }
    if mime.hasPrefix("video/") || ["mp4", "mov", "m4v"].contains(ext) { return "film" }
    if mime.hasPrefix("audio/") || ["mp3", "m4a", "wav", "aac"].contains(ext) { return "waveform" }
    if mime == "application/pdf" || ["pdf", "rtf", "doc", "docx", "pages"].contains(ext) { return "doc.richtext" }
    if ["zip", "gz", "tar", "rar", "7z"].contains(ext) || mime.contains("zip") { return "doc.zipper" }
    return "doc"
  }
}
