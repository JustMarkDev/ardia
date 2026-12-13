import ArdiaCoreKit
import ArdiaSystem
import Foundation

nonisolated struct CoreLinkGate: ExternalLinkGate {
  func check(_ text: String, source: ExternalSource) -> CheckedLink? {
    guard let validated = try? validateExternalUrl(text: text, source: Self.urlSource(source)), validated.kind == .web else { return nil }
    let display = validated.display
    let host = display.hostIsLookalike || display.hostUnicode.isEmpty ? display.host : display.hostUnicode
    return CheckedLink(url: validated.url, host: host.hasPrefix("www.") ? String(host.dropFirst(4)) : host)
  }

  static func urlSource(_ source: ExternalSource) -> UrlSource {
    switch source {
    case .shareExtension: .shareExtension
    case .actionExtension: .actionExtension
    case .widget: .widget
    case .intent: .intent
    }
  }
}
