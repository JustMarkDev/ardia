import ArdiaDesign
import SwiftUI

public enum GallerySection: String, CaseIterable, Sendable {
  case foundations
  case components
  case patterns

  var title: String {
    switch self {
    case .foundations: "Foundations"
    case .components: "Components"
    case .patterns: "Patterns"
    }
  }
}

enum GalleryAppearance: String, CaseIterable {
  case system
  case light
  case dark

  var title: String {
    switch self {
    case .system: "System"
    case .light: "Light"
    case .dark: "Dark"
    }
  }

  var scheme: ColorScheme? {
    switch self {
    case .system: nil
    case .light: .light
    case .dark: .dark
    }
  }
}

public struct DesignSystemGallery: View {
  @State private var section: GallerySection
  @State private var appearance = GalleryAppearance.system
  @State private var preset = SpacePreset.plum
  @State private var clarity = GlassClarity.standard.value
  @Environment(\.colorScheme) private var systemScheme

  public init(section: GallerySection = .foundations) {
    _section = State(initialValue: section)
  }

  public var body: some View {
    let scheme = appearance.scheme ?? systemScheme
    ScrollView {
      VStack(alignment: .leading, spacing: Spacing.large) {
        controls
        switch section {
        case .foundations: GalleryFoundations(preset: preset, clarity: $clarity)
        case .components: GalleryComponents(preset: preset, clarity: GlassClarity(clarity))
        case .patterns: GalleryPatterns(preset: preset, clarity: GlassClarity(clarity))
        }
      }
      .padding(.horizontal, Spacing.page)
      .padding(.vertical, Spacing.large)
    }
    .background(ColorRoles.groupedCanvasSurface.style)
    .environment(\.colorScheme, scheme)
    #if os(iOS)
    .toolbarColorScheme(scheme, for: .navigationBar)
    #endif
    .navigationTitle("Design System")
    .accessibilityIdentifier("design-system-gallery")
  }

  private var controls: some View {
    VStack(alignment: .leading, spacing: Spacing.small) {
      Picker("Section", selection: $section) {
        ForEach(GallerySection.allCases, id: \.self) { Text($0.title).tag($0) }
      }
      .pickerStyle(.segmented)
      Picker("Appearance", selection: $appearance) {
        ForEach(GalleryAppearance.allCases, id: \.self) { Text($0.title).tag($0) }
      }
      .pickerStyle(.segmented)
      ScrollView(.horizontal) {
        HStack(spacing: Spacing.tight) {
          ForEach(SpacePreset.allCases, id: \.self) { option in
            Button {
              preset = option
            } label: {
              Circle()
                .fill(RGBA(option.swatch).color)
                .frame(width: GalleryMetrics.swatch, height: GalleryMetrics.swatch)
                .overlay {
                  Circle().strokeBorder(SemanticColor.text.scheme.style, lineWidth: option == preset ? 2 : 0)
                }
                .frame(width: HitTarget.minimum, height: HitTarget.minimum)
            }
            .buttonStyle(.ardiaGlyphOnGlass)
            .accessibilityLabel(option.name)
            .accessibilityAddTraits(option == preset ? .isSelected : [])
          }
        }
      }
      .scrollIndicators(.hidden)
    }
  }
}

enum GalleryMetrics {
  static let swatch: CGFloat = 28
  static let colorChip: CGFloat = 40
  static let contrastSample: CGFloat = 132
  static let radiusSample: CGFloat = 88
  static let spacingBarHeight: CGFloat = 12
  static let stageHeight: CGFloat = 176
  static let colorColumn: CGFloat = 150
}

struct GalleryCard<Content: View>: View {
  let title: String
  let detail: String?
  let content: Content

  init(_ title: String, detail: String? = nil, @ViewBuilder content: () -> Content) {
    self.title = title
    self.detail = detail
    self.content = content()
  }

  var body: some View {
    VStack(alignment: .leading, spacing: Spacing.small) {
      VStack(alignment: .leading, spacing: Spacing.scale[2]) {
        Text(title).textRole(.title).accessibilityAddTraits(.isHeader)
        if let detail {
          Text(detail).textRole(.supporting).foregroundStyle(SemanticColor.supporting.scheme.style)
        }
      }
      content
    }
    .padding(Spacing.page)
    .frame(maxWidth: .infinity, alignment: .leading)
    .background(SemanticColor.panel.scheme.style, in: .rect(cornerRadius: Radius.card, style: .continuous))
    .containerShape(.rect(cornerRadius: Radius.card, style: .continuous))
  }
}

struct GalleryStage<Content: View>: View {
  let preset: SpacePreset
  let content: Content
  @Environment(\.colorScheme) private var scheme

  init(preset: SpacePreset, @ViewBuilder content: () -> Content) {
    self.preset = preset
    self.content = content()
  }

  var body: some View {
    ZStack {
      SpaceGradient(look: SpaceLook(preset: preset), incognito: false, dark: scheme == .dark)
      content.padding(Spacing.page)
    }
    .frame(height: GalleryMetrics.stageHeight)
    .clipShape(.rect(cornerRadius: Radius.control, style: .continuous))
  }
}

struct GlassBarSample: View {
  let preset: SpacePreset
  let clarity: GlassClarity

  var body: some View {
    let look = SpaceLook(preset: preset)
    let plain = GlassTokens.glass(clarity: clarity, interactive: true, tint: nil, incognito: false)
    let tinted = GlassTokens.glass(clarity: clarity, interactive: true, tint: SpaceInk.glassTint(for: look, incognito: false), incognito: false)
    GlassEffectContainer(spacing: GlassTokens.barMergeSpacing) {
      HStack(spacing: GlassTokens.barMergeSpacing) {
        Image(systemName: "square.on.square")
          .frame(width: BarInsets.control, height: BarInsets.control)
          .clarityGlass(plain, clarity: clarity, in: .circle)
        Label("ardia.dev", systemImage: "lock.fill")
          .labelStyle(.titleAndIcon)
          .fixedFont(.barHost)
          .frame(maxWidth: .infinity, minHeight: BarInsets.control)
          .clarityGlass(tinted, clarity: clarity, in: .capsule)
        Image(systemName: "ellipsis")
          .frame(width: BarInsets.control, height: BarInsets.control)
          .clarityGlass(plain, clarity: clarity, in: .circle)
      }
    }
    .foregroundStyle(ColorRoles.barInk.style)
    .accessibilityElement(children: .combine)
  }
}

extension Font.Weight {
  var galleryName: String {
    switch self {
    case .bold: "Bold"
    case .semibold: "Semibold"
    case .medium: "Medium"
    default: "Regular"
    }
  }
}

extension DebugScreenLink {
  public static let designSystemGallery = DebugScreenLink { AnyView(DesignSystemGallery()) }
}
