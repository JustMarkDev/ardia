#if canImport(UIKit)
import ArdiaDesign
import ArdiaWeb
import SwiftUI

struct PagePlaceholder: View {
  let page: PageState
  let snapshot: Image?

  @State private var contentShown = false

  var body: some View {
    ZStack {
      background
        .overlay(alignment: .top) {
          if let snapshot {
            snapshot.resizable().aspectRatio(contentMode: .fill)
          }
        }
        .clipped()
      if snapshot == nil {
        content
          .opacity(contentShown ? 1 : 0)
          .task {
            try? await Task.sleep(for: .milliseconds(250))
            withAnimation(Motion.fade) { contentShown = true }
          }
      }
    }
    .ignoresSafeArea()
    .allowsHitTesting(false)
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(String(localized: "Loading \(page.title.isEmpty ? page.barHost : page.title)"))
  }

  private var themed: RGB? {
    guard let color = page.themeColor, PageTone.luminance(red: color.red, green: color.green, blue: color.blue) < 0.94 else { return nil }
    return color
  }

  private var background: some View {
    Group {
      if let themed {
        Color(rgb: themed)
      } else {
        Color(uiColor: .systemBackground)
      }
    }
  }

  private var content: some View {
    let dark = themed.map { PageTone.luminance(red: $0.red, green: $0.green, blue: $0.blue) <= 0.55 }
    let ink: Color? = dark.map { $0 ? .white.opacity(0.92) : .black.opacity(0.85) }
    let hostInk: Color? = dark.map { $0 ? .white.opacity(0.6) : .black.opacity(0.55) }
    return VStack(spacing: Spacing.small) {
      Favicon(image: nil, pageURL: page.url?.absoluteString, size: FaviconSize.placeholder)
        .shadow(color: .black.opacity(0.08), radius: 6, y: 2)
      if !page.title.isEmpty, page.title != page.barHost {
        Text(page.title)
          .font(.body.weight(.semibold))
          .lineLimit(3)
          .multilineTextAlignment(.center)
          .foregroundStyle(ink ?? .primary)
      }
      Text(page.barHost)
        .font(.subheadline)
        .lineLimit(1)
        .foregroundStyle(hostInk ?? .secondary)
    }
    .padding(.horizontal, Spacing.section)
  }
}
#endif
