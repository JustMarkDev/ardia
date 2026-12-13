import Foundation

public nonisolated struct DownloadActivityAttributes: Codable, Hashable, Sendable {
  public enum Phase: String, Codable, Hashable, Sendable {
    case running
    case done
    case failed
  }

  public struct ContentState: Codable, Hashable, Sendable {
    public var bytes: Int64
    public var total: Int64?
    public var phase: Phase
    public var detail: String?

    public init(bytes: Int64, total: Int64?, phase: Phase = .running, detail: String? = nil) {
      self.bytes = bytes
      self.total = total
      self.phase = phase
      self.detail = detail
    }

    public var fraction: Double? {
      guard let total, total > 0 else { return nil }
      return min(max(Double(bytes) / Double(total), 0), 1)
    }

    public var progressText: String {
      let format = ByteCountFormatStyle(style: .file)
      guard let total, total > 0 else { return max(bytes, 0).formatted(format) }
      return String(localized: "\(min(max(bytes, 0), total).formatted(format)) of \(total.formatted(format))")
    }
  }

  public var downloadID: String
  public var title: String
  public var site: String?

  public init(downloadID: String, title: String, site: String?) {
    self.downloadID = downloadID
    self.title = title
    self.site = site
  }
}
