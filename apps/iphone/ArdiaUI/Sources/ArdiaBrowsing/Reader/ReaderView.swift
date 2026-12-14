#if canImport(UIKit)
import ArdiaDesign
import ArdiaWeb
import SwiftUI

struct ReaderView: View {
  let phase: ReaderPhase?
  let done: () -> Void

  @Environment(\.colorScheme) private var scheme
  @AppStorage("reader.step") private var step = ReaderPreferences.defaultStep
  @AppStorage("reader.serif") private var serif = true
  @AppStorage("reader.theme") private var themeName = ""

  private var preferences: ReaderPreferences {
    ReaderPreferences(step: step, serif: serif, theme: ReaderTheme(rawValue: themeName))
  }

  private var theme: ReaderTheme { preferences.theme ?? (scheme == .dark ? .dark : .light) }
  private var ink: Color { ReaderInk.ink(theme) }

  var body: some View {
    ZStack(alignment: .top) {
      ReaderInk.background(theme).ignoresSafeArea()
      content
        .animation(Motion.fade, value: arrived)
      topBand
    }
    .environment(\.colorScheme, theme == .dark ? .dark : .light)
  }

  private var arrived: Bool {
    switch phase {
    case .article, .notFound: true
    case .loading, nil: false
    }
  }

  @ViewBuilder
  private var content: some View {
    switch phase {
    case .article(let article):
      ScrollView {
        ReaderArticleView(article: article, preferences: preferences, ink: ink)
          .frame(maxWidth: 680)
          .padding(.horizontal, Spacing.medium)
          .padding(.top, 62)
          .padding(.bottom, 40)
          .frame(maxWidth: .infinity)
      }
      .scrollEdgeEffectStyle(.soft, for: .top)
      .transition(.opacity)
    case .notFound:
      ContentUnavailableView(String(localized: "No Article Found"), systemImage: "doc.plaintext")
        .foregroundStyle(ink)
        .transition(.opacity)
    case .loading, nil:
      VStack(spacing: Spacing.small) {
        ProgressView()
        Text(String(localized: "Loading Article…")).foregroundStyle(ink.opacity(0.6))
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity)
      .transition(.opacity)
    }
  }

  private var topBand: some View {
    GlassEffectContainer {
      HStack {
        Menu {
          Button(String(localized: "Smaller Text"), systemImage: "textformat.size.smaller") { step = preferences.shrunk().step }
            .disabled(!preferences.canShrink)
          Button(String(localized: "Larger Text"), systemImage: "textformat.size.larger") { step = preferences.grown().step }
            .disabled(!preferences.canGrow)
          Picker(String(localized: "Font"), selection: $serif) {
            Text("New York").tag(true)
            Text("San Francisco").tag(false)
          }
          .pickerStyle(.inline)
          Picker(String(localized: "Theme"), selection: themeBinding) {
            Text(String(localized: "Light")).tag(ReaderTheme.light)
            Text(String(localized: "Sepia")).tag(ReaderTheme.sepia)
            Text(String(localized: "Dark")).tag(ReaderTheme.dark)
          }
          .pickerStyle(.inline)
        } label: {
          Image(systemName: "textformat.size")
            .font(.system(size: 17, weight: .medium))
            .frame(width: 30, height: 30)
        }
        .buttonStyle(.glass)
        .buttonBorderShape(.circle)
        .accessibilityLabel(String(localized: "Text Appearance"))
        Spacer()
        Button(action: done) {
          Text(String(localized: "Done")).font(.body.weight(.semibold)).padding(.horizontal, Spacing.hairline).frame(minHeight: 30)
        }
        .buttonStyle(.glass)
        .buttonBorderShape(.capsule)
      }
      .padding(.horizontal, Spacing.page)
      .frame(minHeight: 46)
    }
  }

  private var themeBinding: Binding<ReaderTheme> {
    Binding(get: { theme }, set: { themeName = $0.rawValue })
  }
}

enum ReaderInk {
  static func background(_ theme: ReaderTheme) -> Color {
    switch theme {
    case .light: Color(red: 1, green: 1, blue: 1)
    case .sepia: Color(red: 0xF8 / 255, green: 0xF1 / 255, blue: 0xE3 / 255)
    case .dark: Color(red: 0x12 / 255, green: 0x12 / 255, blue: 0x14 / 255)
    }
  }

  static func ink(_ theme: ReaderTheme) -> Color {
    switch theme {
    case .light: Color(red: 0x1C / 255, green: 0x1C / 255, blue: 0x1E / 255)
    case .sepia: Color(red: 0x4F / 255, green: 0x32 / 255, blue: 0x1C / 255)
    case .dark: Color(red: 0xE3 / 255, green: 0xE3 / 255, blue: 0xE6 / 255)
    }
  }
}

struct ReaderArticleView: View {
  let article: ReaderArticle
  let preferences: ReaderPreferences
  let ink: Color

  private var size: CGFloat { CGFloat(preferences.bodySize) }
  private var design: Font.Design { preferences.serif ? .serif : .default }

  var body: some View {
    VStack(alignment: .leading, spacing: size * 0.9) {
      VStack(alignment: .leading, spacing: 10) {
        if !article.source.isEmpty {
          Text(article.source).font(.subheadline.weight(.medium)).foregroundStyle(ink.opacity(0.6)).lineLimit(2)
        }
        Text(article.title)
          .font(.system(size: size * 1.55, weight: .bold, design: design))
          .lineSpacing(size * 1.55 * 0.2)
          .foregroundStyle(ink)
          .accessibilityAddTraits(.isHeader)
        Text(String(localized: "\(article.minutes) min read")).font(.subheadline).foregroundStyle(ink.opacity(0.6))
      }
      if let lead = article.leadImage { ReaderImage(url: lead, caption: "", ink: ink) }
      ForEach(Array(article.blocks.enumerated()), id: \.offset) { _, block in
        blockView(block)
      }
    }
    .textSelection(.enabled)
  }

  @ViewBuilder
  private func blockView(_ block: ReaderArticle.Block) -> some View {
    switch block {
    case .heading(let text, let level):
      Text(text)
        .font(.system(size: size * (level <= 2 ? 1.3 : 1.12), weight: .semibold, design: design))
        .foregroundStyle(ink)
        .accessibilityAddTraits(.isHeader)
    case .paragraph(let text):
      bodyText(text)
    case .quote(let text):
      bodyText(text).italic().padding(.leading, 14).overlay(alignment: .leading) { Rectangle().fill(ink.opacity(0.25)).frame(width: 3) }
    case .listItem(let text, let ordered):
      HStack(alignment: .firstTextBaseline, spacing: Spacing.tight) {
        Text(ordered ? "–" : "•").foregroundStyle(ink.opacity(0.6))
        bodyText(text)
      }
    case .code(let text):
      ScrollView(.horizontal) {
        Text(text).font(.system(size: size * 0.8, design: .monospaced)).foregroundStyle(ink).padding(Spacing.small)
      }
      .background(ink.opacity(0.06), in: .rect(cornerRadius: 10))
    case .image(let url, let caption):
      ReaderImage(url: url, caption: caption, ink: ink)
    }
  }

  private func bodyText(_ text: String) -> some View {
    Text(text)
      .font(.system(size: size, design: design))
      .lineSpacing(size * 0.52)
      .foregroundStyle(ink)
      .frame(maxWidth: .infinity, alignment: .leading)
  }
}

private struct ReaderImage: View {
  let url: URL
  let caption: String
  let ink: Color

  var body: some View {
    VStack(alignment: .leading, spacing: 6) {
      AsyncImage(url: url) { image in
        image.resizable().aspectRatio(contentMode: .fit).clipShape(.rect(cornerRadius: Radius.control))
      } placeholder: {
        Color.clear.frame(height: 0)
      }
      if !caption.isEmpty {
        Text(caption).font(.footnote).foregroundStyle(ink.opacity(0.6))
      }
    }
    .accessibilityElement(children: .combine)
  }
}
#endif
