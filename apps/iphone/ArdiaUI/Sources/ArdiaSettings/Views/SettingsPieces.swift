#if os(iOS)
import ArdiaDesign
import SwiftUI
import UIKit

enum SettingsTiles {
  static func color(_ name: String) -> RGB {
    switch name {
    case "green": SettingsTint.green
    case "orange": SettingsTint.orange
    case "indigo": SettingsTint.indigo
    case "blue": SettingsTint.blue
    case "teal": SettingsTint.teal
    case "purple": SettingsTint.purple
    case "red": SettingsTint.red
    case "deepBlue": SettingsTint.deepBlue
    case "yellow": SettingsTint.yellow
    default: SettingsTint.neutral
    }
  }
}

struct TileLabel: View {
  let title: String
  let systemImage: String
  let tint: RGB

  @Environment(\.dynamicTypeSize) private var typeSize

  var body: some View {
    if typeSize.isAccessibilitySize {
      VStack(alignment: .leading, spacing: Spacing.tight) {
        SettingsIconTile(systemImage: systemImage, tint: tint)
        Text(title)
      }
      .accessibilityElement(children: .combine)
    } else {
      Label {
        Text(title)
      } icon: {
        SettingsIconTile(systemImage: systemImage, tint: tint)
      }
    }
  }
}

struct DescriptionLabel: View {
  let title: String
  let detail: String

  var body: some View {
    VStack(alignment: .leading, spacing: 2) {
      Text(title)
      if !detail.isEmpty {
        Text(detail)
          .font(.footnote)
          .foregroundStyle(.secondary)
      }
    }
  }
}

struct WarningInk: ShapeStyle {
  func resolve(in environment: EnvironmentValues) -> Color {
    environment.colorScheme == .dark ? Color(red: 1, green: 0.62, blue: 0.04) : Color(red: 0.72, green: 0.35, blue: 0)
  }
}

struct SettingsHeroView<Accessory: View>: View {
  let title: String
  let subtitle: StatusLine?
  let systemImage: String
  let tint: RGB
  @ViewBuilder var accessory: Accessory

  var body: some View {
    Section {
      VStack(spacing: Spacing.small) {
        SettingsIconTile(systemImage: systemImage, tint: tint, baseSide: 64)
        VStack(spacing: Spacing.hairline) {
          Text(title)
            .font(.title2.bold())
            .multilineTextAlignment(.center)
            .accessibilityAddTraits(.isHeader)
          if let subtitle {
            Text(subtitle.text)
              .font(.subheadline)
              .foregroundStyle(subtitle.isWarning ? AnyShapeStyle(WarningInk()) : AnyShapeStyle(.secondary))
              .multilineTextAlignment(.center)
              .contentTransition(.opacity)
          }
        }
        accessory
      }
      .frame(maxWidth: .infinity)
      .listRowBackground(Color.clear)
      .listRowInsets(EdgeInsets(top: 0, leading: Spacing.page, bottom: 0, trailing: Spacing.page))
    }
  }
}

struct SettingsChrome: ViewModifier {
  let title: String
  let hero: Bool
  @State private var heroHidden = false

  func body(content: Content) -> some View {
    content
      .scrollContentBackground(.hidden)
      .background { Color(.systemGroupedBackground).ignoresSafeArea() }
      .scrollEdgeEffectStyle(.hard, for: .top)
      .toolbarBackground(Color(.systemGroupedBackground), for: .navigationBar)
      .toolbarBackgroundVisibility(.visible, for: .navigationBar)
      .contentMargins(.top, 12, for: .scrollContent)
      .scrollBounceBehavior(.basedOnSize)
      .navigationTitle(hero && !heroHidden ? "" : title)
      .navigationBarTitleDisplayMode(.inline)
      .onScrollGeometryChange(for: Bool.self) { geometry in
        geometry.contentOffset.y + geometry.contentInsets.top > 150
      } action: { _, hidden in
        if hero { heroHidden = hidden }
      }
  }
}

extension View {
  func settingsChrome(_ title: String, hero: Bool = false) -> some View {
    modifier(SettingsChrome(title: title, hero: hero))
  }
}

struct BusyButton: View {
  let title: String
  let busyTitle: String?
  let isBusy: Bool
  var role: ButtonRole?
  let action: () -> Void

  var body: some View {
    Button(role: role, action: action) {
      HStack {
        Text(isBusy ? (busyTitle ?? title) : title)
        Spacer()
        if isBusy { ProgressView() }
      }
      .contentShape(.rect)
    }
    .disabled(isBusy)
  }
}

struct SetupStep<Content: View>: View {
  enum Progress: Equatable { case done, current, upcoming }

  let number: Int
  let title: String
  let detail: String
  let progress: Progress
  @ViewBuilder var content: Content
  @ScaledMetric(relativeTo: .body) private var badge: CGFloat = 26

  var body: some View {
    HStack(alignment: .top, spacing: Spacing.small) {
      ZStack {
        Circle().fill(badgeFill)
        if progress == .done {
          Image(systemName: "checkmark")
            .font(.caption.weight(.bold))
            .foregroundStyle(.white)
            .transition(.symbolEffect)
        } else {
          Text(number.formatted())
            .font(.subheadline.weight(.semibold))
            .monospacedDigit()
            .foregroundStyle(progress == .current ? AnyShapeStyle(.white) : AnyShapeStyle(.secondary))
        }
      }
      .frame(width: badge, height: badge)
      .animation(Motion.snap.animation, value: progress)
      .accessibilityHidden(true)
      VStack(alignment: .leading, spacing: Spacing.hairline) {
        Text(title)
          .font(.body.weight(.semibold))
          .foregroundStyle(progress == .upcoming ? AnyShapeStyle(.secondary) : AnyShapeStyle(.primary))
        Text(detail)
          .font(.subheadline)
          .foregroundStyle(.secondary)
          .fixedSize(horizontal: false, vertical: true)
        content.padding(.top, Spacing.hairline)
      }
      .frame(maxWidth: .infinity, alignment: .leading)
    }
    .padding(.vertical, Spacing.hairline)
    .accessibilityElement(children: .contain)
    .accessibilityLabel(Text(stepLabel))
  }

  private var badgeFill: AnyShapeStyle {
    switch progress {
    case .done: AnyShapeStyle(Color.green)
    case .current: AnyShapeStyle(Color.blue)
    case .upcoming: AnyShapeStyle(.fill.tertiary)
    }
  }

  private var stepLabel: String {
    switch progress {
    case .done: String(localized: "Step \(number), done")
    case .current: String(localized: "Step \(number)")
    case .upcoming: String(localized: "Step \(number), later")
    }
  }
}

struct ExternalLinkRow: View {
  let title: String
  let action: () -> Void

  var body: some View {
    Button(action: action) {
      HStack {
        Text(title).foregroundStyle(.tint)
        Spacer()
        Image(systemName: "arrow.up.forward")
          .font(.footnote.weight(.semibold))
          .foregroundStyle(.tertiary)
          .accessibilityHidden(true)
      }
      .contentShape(.rect)
    }
    .accessibilityHint(Text("Opens in a new tab"))
  }
}

struct AppIconImage: View {
  let side: CGFloat

  var body: some View {
    Group {
      if let icon = UIImage(named: AppIcon(alternateName: UIApplication.shared.alternateIconName).previewName) {
        Image(uiImage: icon).resizable()
      } else {
        RoundedRectangle(cornerRadius: side * 0.225, style: .continuous)
          .fill(RGBA(SpacePreset.plum.swatch).color.gradient)
          .overlay { Image(systemName: "safari").font(.system(size: side * 0.5)).foregroundStyle(.white) }
      }
    }
    .frame(width: side, height: side)
    .clipShape(.rect(cornerRadius: side * 0.225, style: .continuous))
    .accessibilityHidden(true)
  }
}
#endif
