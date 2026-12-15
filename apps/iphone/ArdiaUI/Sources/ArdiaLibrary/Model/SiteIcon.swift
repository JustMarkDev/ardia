#if os(iOS)
import SwiftUI
import UIKit

enum SiteIconImages {
  private static let names = [
    "mail.google.com": "gmail",
    "calendar.google.com": "calendar",
    "docs.google.com/": "docs",
    "docs.google.com/document": "docs",
    "drive.google.com": "drive",
    "app.slack.com": "slack",
    "notion.so": "notion",
    "notion.com": "notion",
    "figma.com": "figma",
    "github.com": "github",
    "linear.app": "linear",
    "outlook.office.com": "outlook",
    "outlook.office365.com": "outlook",
    "outlook.live.com": "outlook",
    "youtube.com": "youtube",
    "open.spotify.com": "spotify",
    "google.com": "google",
    "bing.com": "bing",
    "duckduckgo.com": "duckduckgo",
    "ecosia.org": "ecosia",
    "search.brave.com": "brave-search",
    "kagi.com": "kagi",
    "startpage.com": "startpage",
  ]

  static func image(for url: String, dark: Bool) -> Image? {
    guard let parts = URLComponents(string: url),
      let scheme = parts.scheme?.lowercased(), scheme == "http" || scheme == "https",
      parts.user == nil, parts.password == nil, let host = parts.host?.lowercased()
    else { return nil }
    let domain = host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
    let section = parts.percentEncodedPath.split(separator: "/").first ?? ""
    guard let icon = names[domain] ?? names["\(domain)/\(section)"] else { return nil }
    let name = dark && icon == "github" ? "github-dark" : icon
    guard let image = UIImage(named: "site-icons/\(name).png") else { return nil }
    return Image(uiImage: image)
  }
}
#endif
