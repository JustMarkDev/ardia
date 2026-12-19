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

struct SettingsTileMetrics: DynamicProperty {
  @ScaledMetric(relativeTo: .body) private var scale: CGFloat = 1
  @Environment(\.dynamicTypeSize) private var typeSize

  var side: CGFloat { SettingsIconTile.side(base: SettingsIconTile.side, scale: scale) }
  var stacked: Bool { typeSize.isAccessibilitySize }
  var titleInset: CGFloat { stacked ? 0 : side + Spacing.small }
}

struct TileLabel: View {
  let title: String
  let systemImage: String
  let tint: RGB
  var detail: String?
  var appIcon: AppIcon?

  var metrics = SettingsTileMetrics()

  var body: some View {
    let inset = metrics.titleInset
    let layout = metrics.stacked
      ? AnyLayout(VStackLayout(alignment: .leading, spacing: Spacing.tight))
      : AnyLayout(HStackLayout(spacing: Spacing.small))
    layout {
      if let appIcon {
        AppIconImage(icon: appIcon, side: metrics.side)
      } else {
        SettingsIconTile(systemImage: systemImage, tint: tint, tonal: true)
      }
      VStack(alignment: .leading, spacing: Spacing.scale[2]) {
        Text(title)
          .textRole(.body)
        if let detail, !detail.isEmpty {
          Text(detail)
            .textRole(.tiny)
            .foregroundStyle(SemanticColor.supporting.scheme.style)
        }
      }
    }
    .frame(minHeight: SettingsIconTile.side)
    .alignmentGuide(.listRowSeparatorLeading) { dimensions in
      dimensions[.leading] + inset
    }
    .accessibilityElement(children: .combine)
  }
}

extension TileLabel {
  init(_ item: SettingsItem, systemImage: String? = nil, detail: String? = nil) {
    self.init(title: item.title, systemImage: systemImage ?? item.tile.systemImage, tint: SettingsTiles.color(item.tile.tint), detail: detail)
  }
}

struct SettingsFocus: Equatable {
  static let settle: Duration = .milliseconds(500)
  static let hold: Duration = .milliseconds(900)

  var item: SettingsItem
  var isLit = false
}

extension EnvironmentValues {
  @Entry var settingsFocus: SettingsFocus?
}

private struct SettingFlash: View {
  let isLit: Bool
  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  var body: some View {
    ZStack {
      Color(.secondarySystemGroupedBackground)
      SemanticColor.pressed.color
        .opacity(isLit ? 1 : 0)
        .animation((isLit ? Motion.snap : Motion.stage).animation(reduceMotion: reduceMotion), value: isLit)
    }
  }
}

private struct SettingAnchor: ViewModifier {
  let item: SettingsItem
  @Environment(\.settingsFocus) private var focus

  func body(content: Content) -> some View {
    content
      .id(item)
      .listRowBackground(focus?.item == item ? SettingFlash(isLit: focus?.isLit == true) : nil)
  }
}

extension View {
  func setting(_ item: SettingsItem) -> some View {
    modifier(SettingAnchor(item: item))
  }
}

struct SettingToggle: View {
  let item: SettingsItem
  var detail: String?
  @Binding var isOn: Bool

  init(_ item: SettingsItem, detail: String? = nil, isOn: Binding<Bool>) {
    self.item = item
    self.detail = detail
    _isOn = isOn
  }

  var body: some View {
    Toggle(isOn: $isOn) {
      TileLabel(item, detail: detail)
    }
    .setting(item)
  }
}

struct SettingPicker<Choice: Hashable, Options: View>: View {
  let item: SettingsItem
  var systemImage: String?
  @Binding var selection: Choice
  @ViewBuilder var options: Options

  init(_ item: SettingsItem, systemImage: String? = nil, selection: Binding<Choice>, @ViewBuilder options: () -> Options) {
    self.item = item
    self.systemImage = systemImage
    _selection = selection
    self.options = options()
  }

  var body: some View {
    Picker(selection: $selection) {
      options
    } label: {
      TileLabel(item, systemImage: systemImage)
    }
    .pickerStyle(.menu)
    .tint(SemanticColor.supporting.color)
    .setting(item)
  }
}

struct SettingsPageLink: View {
  let page: SettingsPage
  var title: String?
  var value: String?
  var appIcon: AppIcon?

  var body: some View {
    NavigationLink(value: page) {
      let label = TileLabel(title: title ?? page.title, systemImage: page.tile.systemImage, tint: SettingsTiles.color(page.tile.tint), appIcon: appIcon)
      if let value = appIcon?.summary ?? value {
        LabeledContent {
          Text(value)
            .textRole(.supporting)
            .foregroundStyle(SemanticColor.supporting.scheme.style)
            .contentTransition(.opacity)
            .animation(Motion.fade, value: value)
        } label: {
          label
        }
      } else {
        label
      }
    }
  }
}

extension EnvironmentValues {
  @Entry var settingsHeroVisible: Binding<Bool>?
}

struct SettingsHeroView<Accessory: View>: View {
  @Environment(\.settingsHeroVisible) private var visible
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var appeared = false
  let title: String
  let subtitle: StatusLine?
  let systemImage: String
  let tint: RGB
  @ViewBuilder var accessory: Accessory

  var body: some View {
    Section {
      VStack(spacing: Spacing.small) {
        SettingsIconTile(systemImage: systemImage, tint: tint, baseSide: 64)
          .scaleEffect(appeared || reduceMotion ? 1 : 0.86)
          .opacity(appeared ? 1 : 0)
          .animation(Motion.handoff.animation(reduceMotion: reduceMotion), value: appeared)
          .onAppear { appeared = true }
        VStack(spacing: Spacing.hairline) {
          Text(title)
            .textRole(.heading)
            .multilineTextAlignment(.center)
            .accessibilityAddTraits(.isHeader)
            .onScrollVisibilityChange(threshold: 0.5) { [visible] shown in
              visible?.wrappedValue = shown
            }
          if let subtitle {
            Text(subtitle.text)
              .textRole(.tiny)
              .foregroundStyle(subtitle.isWarning ? AnyShapeStyle(ColorRoles.warningInk.style) : AnyShapeStyle(SemanticColor.supporting.scheme.style))
              .multilineTextAlignment(.center)
              .contentTransition(.opacity)
              .animation(Motion.fade, value: subtitle.text)
          }
        }
        accessory
      }
      .frame(maxWidth: .infinity)
      .listRowBackground(Color.clear)
      .listRowInsets(EdgeInsets(top: Spacing.tight, leading: Spacing.small, bottom: Spacing.hairline, trailing: Spacing.small))
    }
  }
}

struct SettingsChrome: ViewModifier {
  let title: String
  let hero: Bool
  @State private var heroVisible = true

  func body(content: Content) -> some View {
    content
      .environment(\.defaultMinListRowHeight, HitTarget.control)
      .environment(\.settingsHeroVisible, hero ? $heroVisible : nil)
      .toggleStyle(SwitchToggleStyle(tint: ColorRoles.settingsSwitchTint))
      .listSectionSpacing(Spacing.medium)
      .scrollContentBackground(.hidden)
      .background { Color(.systemGroupedBackground).ignoresSafeArea() }
      .scrollEdgeEffectStyle(.hard, for: .top)
      .toolbarBackground(Color(.systemGroupedBackground), for: .navigationBar)
      .toolbarBackgroundVisibility(.visible, for: .navigationBar)
      .contentMargins(.top, Spacing.small, for: .scrollContent)
      .scrollBounceBehavior(.basedOnSize)
      .navigationTitle(title)
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        if hero {
          ToolbarItem(placement: .principal) {
            Text(title)
              .textRole(.label)
              .lineLimit(1)
              .opacity(heroVisible ? 0 : 1)
              .accessibilityHidden(heroVisible)
              .animation(Motion.fade, value: heroVisible)
          }
        }
      }
  }
}

extension View {
  func settingsChrome(_ title: String, hero: Bool = false) -> some View {
    modifier(SettingsChrome(title: title, hero: hero))
  }
}

struct SettingsActionRow: View {
  let title: String
  var systemImage: String?
  var busyTitle: String?
  var isBusy = false
  var role: ButtonRole?
  let action: () -> Void
  var item: SettingsItem?
  @Environment(\.isEnabled) private var isEnabled
  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  var body: some View {
    if let item {
      row.setting(item)
    } else {
      row
    }
  }

  private var row: some View {
    let loading = LoadingPresentation(isLoading: isBusy, reduceMotion: reduceMotion)
    return Button(role: role, action: action) {
      HStack(spacing: Spacing.tight) {
        let shownTitle = isBusy ? (busyTitle ?? title) : title
        if let systemImage {
          TileLabel(title: shownTitle, systemImage: systemImage, tint: role == .destructive ? SettingsTint.red : SettingsTint.blue)
        } else {
          Text(shownTitle).textRole(.body)
        }
        Spacer(minLength: 0)
        if isBusy {
          LoadingIndicator(loading.indicator, tint: SemanticColor.supporting.color)
            .accessibilityHidden(true)
        }
      }
      .foregroundStyle((role == .destructive ? SemanticColor.destructive : .accent).scheme.style)
      .contentShape(.rect)
    }
    .buttonStyle(.ardiaRow)
    .opacity(loading.chromeOpacity(isEnabled: isEnabled))
    .disabled(loading.blocksActivation)
  }
}

extension SettingsActionRow {
  init(_ item: SettingsItem, action: @escaping () -> Void) {
    self.init(title: item.title, systemImage: item.tile.systemImage, action: action, item: item)
  }
}

struct SetupStep<Content: View>: View {
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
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
            .textRole(.tiny)
            .fontWeight(.bold)
            .foregroundStyle(SemanticPalette.onAccent.style)
            .transition(.opacity)
        } else {
          Text(number.formatted())
            .textRole(.supporting)
            .fontWeight(.semibold)
            .monospacedDigit()
            .foregroundStyle((progress == .current ? SemanticPalette.onAccent : SemanticColor.supporting.scheme).style)
        }
      }
      .frame(width: badge, height: badge)
      .animation(Motion.snap.animation(reduceMotion: reduceMotion), value: progress)
      .accessibilityHidden(true)
      VStack(alignment: .leading, spacing: Spacing.hairline) {
        Text(title)
          .textRole(.label)
          .foregroundStyle((progress == .upcoming ? SemanticColor.supporting : .text).scheme.style)
        Text(detail)
          .textRole(.tiny)
          .foregroundStyle(SemanticColor.supporting.scheme.style)
          .fixedSize(horizontal: false, vertical: true)
        content.padding(.top, Spacing.hairline)
      }
      .frame(maxWidth: .infinity, alignment: .leading)
    }
    .padding(.vertical, Spacing.hairline)
    .accessibilityElement(children: .contain)
    .accessibilityLabel(Text(stepLabel))
  }

  private var badgeFill: Color {
    switch progress {
    case .done: SemanticColor.success.color
    case .current: SemanticColor.accent.color
    case .upcoming: SemanticColor.rest.color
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
  let systemImage: String
  let action: () -> Void

  var body: some View {
    Button(action: action) {
      HStack {
        TileLabel(title: title, systemImage: systemImage, tint: SettingsTint.blue)
        Spacer()
        Image(systemName: "arrow.up.forward")
          .textRole(.caption)
          .fontWeight(.semibold)
          .foregroundStyle(SemanticColor.icon.scheme.style)
          .accessibilityHidden(true)
      }
      .contentShape(.rect)
    }
    .buttonStyle(.ardiaRow)
    .foregroundStyle(SemanticColor.accent.scheme.style)
    .accessibilityHint(Text("Opens in a new tab"))
  }
}

struct AppIconImage: View {
  let icon: AppIcon
  let side: CGFloat

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: side * 0.225, style: .continuous)
    Group {
      if let image = UIImage(named: icon.previewName) {
        Image(uiImage: image).resizable().interpolation(.high)
      } else {
        shape.fill(RGBA(SpacePreset.plum.swatch).color.gradient)
          .overlay { Image(systemName: "safari").font(.system(size: side * 0.5)).foregroundStyle(.white) }
      }
    }
    .frame(width: side, height: side)
    .clipShape(shape)
    .overlay { shape.strokeBorder(.separator, lineWidth: 0.5) }
    .accessibilityHidden(true)
  }
}
#endif
