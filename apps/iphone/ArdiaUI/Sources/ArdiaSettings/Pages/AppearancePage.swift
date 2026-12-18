#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct AppearancePage: View {
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  let services: any SettingsServices
  @Environment(AppModel.self) private var model
  @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
  @State private var clarityDraft: GlassClarity?

  var body: some View {
    let style = services.choice(.interfaceStyle, as: InterfaceStyle.self)
    let storedClarity = GlassClarity(services.number(.glassClarity))
    let clarity = clarityDraft ?? storedClarity
    let look = model.spaceLook
    let editedPreset = services.text(.color).flatMap(SpacePreset.init(rawValue:)).flatMap { services.editedPreset($0) == nil ? nil : $0 }
    Form {
      Section {
        AppearancePreview(look: look, style: style, clarity: clarity, matchesPage: services.bool(.barMatchesPage))
          .listRowInsets(EdgeInsets())
          .listRowBackground(Color.clear)
      }
      Section(String(localized: "Theme")) {
        SwatchGrid(services: services, selected: services.selectedSwatch(shown: look)) { choice in
          if choice == ThemeChoice.custom {
            services.chooseCustomTheme(shown: look)
          } else {
            services.set(.color, to: .text(choice))
          }
        }
        Picker(selection: Binding(
          get: { SchemeChoice.shown(services.choice(.schemeChoice, as: SchemeChoice.self), syncs: services.offers.sync) },
          set: { choice in
            var transaction = Transaction()
            transaction.disablesAnimations = true
            withTransaction(transaction) {
              switch choice {
              case .light: model.preferredDark = false
              case .dark: model.preferredDark = true
              case .system: model.preferredDark = nil
              case .matchMac: break
              }
            }
            services.setChoice(.schemeChoice, choice)
          }
        )) {
          ForEach(SchemeChoice.offered(syncs: services.offers.sync)) { choice in
            Text(choice.title).tag(choice)
          }
        } label: {
          TileLabel(title: String(localized: "Light or Dark"), systemImage: "circle.lefthalf.filled", tint: SettingsTint.indigo)
        }
        .pickerStyle(.menu)
        .tint(SemanticColor.supporting.color)
        if services.themes != nil {
          SettingsPageLink(page: .theme, title: String(localized: "Edit Theme"))
          if let editedPreset {
            SettingsActionRow(title: String(localized: "Reset to \(editedPreset.name)"), systemImage: "arrow.counterclockwise") { services.resetPresetTheme(editedPreset) }
          }
        }
        if services.sync.isEnabled {
          Toggle(isOn: Binding(get: { services.value(.color) == .unset }, set: { services.matchMyMac($0, shown: look) })) {
            TileLabel(title: String(localized: "Match My Mac"), systemImage: "macbook", tint: SettingsTint.blue)
          }
        }
      }
      Section {
        StylePictures(selected: style, look: look) { services.setChoice(.interfaceStyle, $0) }
        if style == .glass {
          ClaritySlider(stored: storedClarity, draft: $clarityDraft) { services.set(.glassClarity, to: .number($0.value)) }
            .disabled(reduceTransparency)
        }
        Toggle(isOn: services.binding(.barMatchesPage)) {
          TileLabel(title: String(localized: "Match Bar to Page"), systemImage: "paintbrush.fill", tint: SettingsTint.indigo)
        }
        Picker(selection: services.choiceBinding(.barTint, as: BarTint.self)) {
          ForEach(BarTint.allCases) { Text($0.title).tag($0) }
        } label: {
          TileLabel(title: String(localized: "Bar Tint"), systemImage: "drop.fill", tint: SettingsTint.teal)
        }
        .pickerStyle(.menu)
        .tint(SemanticColor.supporting.color)
        Toggle(isOn: services.binding(.tintNewTabMenu)) {
          TileLabel(title: String(localized: "Tint New Tab Menu"), systemImage: "plus.circle.fill", tint: SettingsTint.purple)
        }
      } header: {
        Text("Bar")
      } footer: {
        if reduceTransparency { Text("Reduce Transparency makes the bar opaque.").textRole(.tiny) }
      }
      if services.offers.appIcons {
        Section {
          SettingsPageLink(page: .appIcon, appIcon: services.appIcon)
        }
      }
    }
    .animation(reduceMotion ? nil : Motion.layout.animation, value: style)
    .settingsChrome(SettingsPage.appearance.title)
  }
}

struct ClaritySlider: View {
  let stored: GlassClarity
  @Binding var draft: GlassClarity?
  let commit: (GlassClarity) -> Void

  var body: some View {
    let shown = draft ?? stored
    VStack(spacing: Spacing.tight) {
      HStack {
        Text("Clarity")
        Spacer(minLength: Spacing.small)
        Text(shown.title())
          .foregroundStyle(SemanticColor.supporting.scheme.style)
          .monospacedDigit()
      }
      .accessibilityHidden(true)
      Slider(value: Binding(get: { shown.value }, set: { draft = GlassClarity($0) })) {
        Text("Glass Clarity")
      } onEditingChanged: { editing in
        if !editing { settle() }
      }
      .accessibilityValue(Text(shown.title()))
      .accessibilityAdjustableAction { direction in
        switch direction {
        case .increment: commit(shown.stepped(true))
        case .decrement: commit(shown.stepped(false))
        @unknown default: break
        }
      }
      HStack {
        Text("Frosted")
        Spacer(minLength: Spacing.small)
        Text("Clear")
      }
      .textRole(.caption)
      .foregroundStyle(SemanticColor.supporting.scheme.style)
      .accessibilityHidden(true)
    }
    .padding(.vertical, Spacing.tight)
    .onDisappear(perform: settle)
  }

  private func settle() {
    guard let draft else { return }
    self.draft = nil
    if draft != stored { commit(draft) }
  }
}

struct SwatchGrid: View {
  let services: any SettingsServices
  let selected: String?
  let pick: (String) -> Void

  private static let rainbow = stride(from: 0.0, through: 1.0, by: 1.0 / 6).map { HSL(hue: $0.truncatingRemainder(dividingBy: 1), saturation: 0.7, lightness: 0.6).rgb }

  var body: some View {
    let presets = SpacePreset.allCases
    Grid(horizontalSpacing: 0, verticalSpacing: Spacing.hairline) {
      GridRow {
        ForEach(presets.prefix(5), id: \.self) { swatch($0) }
      }
      GridRow {
        ForEach(presets.dropFirst(5), id: \.self) { swatch($0) }
        if services.themes != nil { customSwatch }
      }
    }
    .padding(.vertical, Spacing.hairline)
    .sensoryFeedback(.selection, trigger: selected)
  }

  private func swatch(_ preset: SpacePreset) -> some View {
    let edited = services.editedPreset(preset)
    let ring = edited.flatMap { RGB(hexString: $0.accent) } ?? preset.swatch
    let fill = edited.map { gradient($0.palette.compactMap(RGB.init(hexString:))) } ?? AnyShapeStyle(RGBA(preset.swatch).color)
    return choice(preset.rawValue, fill: fill, ring: RGBA(ring).color, label: edited == nil ? preset.name : String(localized: "\(preset.name), edited"))
  }

  private var customSwatch: some View {
    let saved = services.text(.customTheme).flatMap { services.themes?.own(color: ThemeChoice.custom, custom: $0, presets: nil, dark: false) }
    let ring = saved.flatMap { RGB(hexString: $0.accent) }.map { RGBA($0).color } ?? Color.gray
    return choice(ThemeChoice.custom, fill: gradient(saved?.palette.compactMap(RGB.init(hexString:)) ?? Self.rainbow), ring: ring, label: String(localized: "Custom"))
  }

  private func gradient(_ colors: [RGB]) -> AnyShapeStyle {
    let stops = colors.count == 1 ? colors + colors : colors
    return AnyShapeStyle(LinearGradient(colors: stops.map { RGBA($0).color }, startPoint: .topLeading, endPoint: .bottomTrailing))
  }

  private func choice(_ id: String, fill: AnyShapeStyle, ring: Color, label: String) -> some View {
    Button { pick(id) } label: {
      Swatch(fill: fill, ring: ring, isSelected: selected == id)
        .frame(maxWidth: .infinity)
    }
    .buttonStyle(.ardiaFilled)
    .accessibilityLabel(Text(label))
    .accessibilityAddTraits(selected == id ? .isSelected : [])
  }
}

struct Swatch: View {
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  let fill: AnyShapeStyle
  let ring: Color
  let isSelected: Bool

  var body: some View {
    Circle()
      .fill(fill)
      .frame(width: 26, height: 26)
      .padding(5)
      .overlay {
        if isSelected { Circle().strokeBorder(ring, lineWidth: 2) }
      }
      .frame(minHeight: HitTarget.minimum)
      .contentShape(.rect)
      .animation(Motion.snap.animation(reduceMotion: reduceMotion), value: isSelected)
  }
}

struct StylePictures: View {
  let selected: InterfaceStyle
  let look: SpaceLook
  let pick: (InterfaceStyle) -> Void

  var body: some View {
    HStack(spacing: Spacing.page) {
      ForEach(InterfaceStyle.allCases) { style in
        Button { pick(style) } label: {
          VStack(spacing: Spacing.tight) {
            StyleThumb(style: style, look: look)
              .frame(height: 96)
              .clipShape(.rect(cornerRadius: Radius.control, style: .continuous))
              .overlay {
                RoundedRectangle(cornerRadius: Radius.control, style: .continuous).strokeBorder(.separator, lineWidth: 0.5)
              }
              .padding(Spacing.hairline)
              .overlay {
                if selected == style {
                  RoundedRectangle(cornerRadius: Radius.card, style: .continuous).strokeBorder(RGBA(SpaceInk.accent(for: look, dark: false).ink).color, lineWidth: 2.5)
                }
              }
            Text(style.title).textRole(.supporting)
            ZStack {
              if selected == style {
                Circle().fill(SemanticColor.accent.scheme.style)
                Image(systemName: "checkmark")
                  .font(.system(size: TextRole.caption.referenceSize, weight: .bold))
                  .foregroundStyle(SemanticPalette.onAccent.style)
              } else {
                Circle().strokeBorder(.tertiary, lineWidth: 1.5)
              }
            }
            .frame(width: 22, height: 22)
          }
          .frame(maxWidth: .infinity)
          .contentShape(.rect)
        }
        .buttonStyle(.ardiaFilled)
        .accessibilityLabel(Text(style.title))
        .accessibilityAddTraits(selected == style ? [.isSelected, .isButton] : .isButton)
      }
    }
    .padding(.vertical, Spacing.tight)
    .sensoryFeedback(.selection, trigger: selected)
  }
}

struct StyleThumb: View {
  let style: InterfaceStyle
  let look: SpaceLook

  var body: some View {
    VStack(spacing: 0) {
      VStack(alignment: .leading, spacing: 5) {
        Capsule().fill(ColorRoles.previewPlaceholderStrong.color).frame(width: 70, height: 6)
        Capsule().fill(RGBA(look.swatch).color.opacity(0.45)).frame(width: 90, height: 6)
        Capsule().fill(ColorRoles.previewPlaceholderMuted.color).frame(width: 75, height: 6)
      }
      .padding(10)
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
      .background(ColorRoles.previewDarkPage.color)
      Capsule()
        .fill(style == .glass ? RGBA(look.swatch).color.mix(with: .black, by: 0.4) : ColorRoles.classicBarSurface.dark.color)
        .frame(height: 20)
        .padding(.horizontal, Spacing.tight)
        .padding(.vertical, 6)
        .frame(maxWidth: .infinity)
        .background(RGBA(look.swatch).color)
    }
    .environment(\.colorScheme, .dark)
  }
}

struct AppearancePreview: View {
  let look: SpaceLook
  let style: InterfaceStyle
  let clarity: GlassClarity
  let matchesPage: Bool
  @Environment(\.colorScheme) private var colorScheme

  var body: some View {
    let pageDark = colorScheme == .light
    let page = pageDark ? ColorRoles.previewDarkPage.color : Color.white
    let ink = pageDark ? Color.white : Color.black
    VStack(spacing: 0) {
      VStack(alignment: .leading, spacing: 10) {
        Capsule().fill(ink.opacity(0.85)).frame(maxWidth: 170).frame(height: 13)
        Rectangle().fill(ink.opacity(0.14)).frame(height: 1)
        Capsule().fill(ink.opacity(0.16)).frame(maxWidth: 270).frame(height: 8)
        Capsule().fill(RGBA(look.swatch).color.opacity(0.45)).frame(maxWidth: 290).frame(height: 8)
        Capsule().fill(ink.opacity(0.16)).frame(maxWidth: 215).frame(height: 8)
      }
      .padding(Spacing.page)
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
      .background(page)
      MiniBar(style: style, clarity: clarity, tint: RGBA(look.swatch).color, dark: matchesPage ? pageDark : colorScheme == .dark)
        .padding(Spacing.small)
        .frame(height: 72)
        .frame(maxWidth: .infinity)
        .background(RGBA(look.swatch).color)
    }
    .frame(height: 184)
    .clipShape(.rect(cornerRadius: Radius.card, style: .continuous))
    .accessibilityElement()
    .accessibilityLabel(Text(label))
    .accessibilityAddTraits(.isImage)
  }

  private var label: String {
    var parts = [String(localized: "Preview"), style.title]
    if style == .glass { parts.append(String(localized: "Clarity \(clarity.title())")) }
    parts.append(matchesPage ? String(localized: "Match Bar to Page on") : String(localized: "Match Bar to Page off"))
    return parts.joined(separator: ", ")
  }
}

struct MiniBar: View {
  let style: InterfaceStyle
  let clarity: GlassClarity
  let tint: Color
  let dark: Bool
  @Environment(\.accessibilityReduceTransparency) private var reduceTransparency

  var body: some View {
    HStack(spacing: Spacing.tight) {
      circle("chevron.left")
      HStack(spacing: 6) {
        Image(systemName: "lock.fill").font(.system(size: TextRole.badge.referenceSize))
        Text(verbatim: "ardia.dev").textRole(.body).lineLimit(1).minimumScaleFactor(0.75)
        Spacer(minLength: 0)
        Image(systemName: "ellipsis").font(.system(size: TextRole.caption.referenceSize))
      }
      .padding(.horizontal, Spacing.small)
      .frame(height: 46)
      .background { surface(Capsule()) }
      circle("plus")
    }
    .foregroundStyle(dark ? .white : .black)
    .environment(\.colorScheme, dark ? .dark : .light)
  }

  private func circle(_ systemImage: String) -> some View {
    Image(systemName: systemImage)
      .font(.system(size: TextRole.supporting.referenceSize, weight: .medium))
      .frame(width: 46, height: 46)
      .background { surface(Circle()) }
  }

  @ViewBuilder
  private func surface(_ shape: some Shape) -> some View {
    switch style {
    case .glass:
      let effective = clarity.chrome(reduceTransparency: reduceTransparency)
      Color.clear
        .clarityGlass(effective.glass.tint(tint.opacity(0.35)), clarity: effective, in: shape)
    case .classic:
      shape.fill(ColorRoles.classicBarSurface.resolved(for: dark ? .dark : .light).color)
    }
  }
}

struct AppIconPage: View {
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  let services: any SettingsServices
  @Environment(\.settingsActions) private var actions
  @ScaledMetric(relativeTo: .body) private var iconSide: CGFloat = 60
  @State private var style: AppIcon.Style?
  @State private var chosen: AppIcon?

  var body: some View {
    let current = chosen ?? services.appIcon
    let shownStyle = style ?? current.style
    let minimum = min(iconSide, 96) + Spacing.tight
    Form {
      Section {
        Picker(String(localized: "Style"), selection: Binding(get: { shownStyle }, set: { style = $0 })) {
          ForEach(AppIcon.Style.allCases) { Text($0.title).tag($0) }
        }
        .pickerStyle(.segmented)
        .labelsHidden()
        .listRowBackground(Color.clear)
        .listRowInsets(EdgeInsets())
      }
      Section {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: minimum), spacing: Spacing.tight, alignment: .top)], spacing: Spacing.medium) {
          ForEach(AppIcon.choices(in: shownStyle)) { icon in
            AppIconChoiceButton(icon: icon, isSelected: icon == current) { choose(icon) }
          }
        }
        .padding(.vertical, Spacing.small)
      }
    }
    .sensoryFeedback(.selection, trigger: current)
    .animation(reduceMotion ? nil : Motion.layout.animation, value: shownStyle)
    .settingsChrome(SettingsPage.appIcon.title)
  }

  private func choose(_ icon: AppIcon) {
    guard icon != (chosen ?? services.appIcon) else { return }
    let previous = chosen
    chosen = icon
    Task {
      if !(await actions.runAndWait(.setAppIcon(icon))) { chosen = previous }
    }
  }
}

struct AppIconChoiceButton: View {
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  let icon: AppIcon
  let isSelected: Bool
  let action: () -> Void
  @ScaledMetric(relativeTo: .body) private var side: CGFloat = 60

  private static let ringGap: CGFloat = Spacing.hairline

  private func artwork(tile: CGFloat) -> some View {
    let outer = RoundedRectangle(cornerRadius: tile * 0.225 + Self.ringGap, style: .continuous)
    return AppIconImage(icon: icon, side: tile)
      .padding(Self.ringGap)
      .overlay { outer.strokeBorder(.tint, lineWidth: 2.5).opacity(isSelected ? 1 : 0) }
      .animation(Motion.snap.animation(reduceMotion: reduceMotion), value: isSelected)
  }

  var body: some View {
    let tile = min(side, 96)
    Button(action: action) {
      VStack(spacing: Spacing.tight) {
        artwork(tile: tile)
        Text(icon.artwork.title)
          .textRole(.caption)
          .foregroundStyle((isSelected ? SemanticColor.text : .supporting).scheme.style)
          .multilineTextAlignment(.center)
      }
      .frame(maxWidth: .infinity)
      .contentShape(.rect)
    }
    .buttonStyle(.ardiaFilled)
    .accessibilityLabel(Text(icon.summary))
    .accessibilityAddTraits(isSelected ? .isSelected : [])
  }
}
#endif
