#if os(iOS)
import ArdiaDesign
import SwiftUI

struct AppearancePage: View {
  let services: any SettingsServices
  @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
  @State private var clarityDraft: GlassClarity?

  private var color: SpacePreset? {
    services.text(.color).flatMap(SpacePreset.init(rawValue:))
  }

  var body: some View {
    let style = services.choice(.interfaceStyle, as: InterfaceStyle.self)
    let storedClarity = GlassClarity(services.number(.glassClarity))
    let clarity = clarityDraft ?? storedClarity
    Form {
      Section {
        AppearancePreview(look: SpaceLook(preset: color ?? .plum), style: style, clarity: clarity, matchesPage: services.bool(.barMatchesPage))
          .padding(.vertical, 4)
      }
      Section(String(localized: "Color")) {
        SwatchGrid(selected: color) { services.set(.color, to: .text($0.rawValue)) }
        if services.offers.sync {
          Toggle(String(localized: "Match My Mac"), isOn: Binding(get: { services.value(.color) == .unset }, set: { on in
            services.set(.color, to: on ? .unset : .text((color ?? .plum).rawValue))
          }))
        }
      }
      Section {
        StylePictures(selected: style, look: SpaceLook(preset: color ?? .plum)) { services.setChoice(.interfaceStyle, $0) }
      } header: {
        Text("Interface Style")
      } footer: {
        if reduceTransparency { Text("Reduce Transparency makes the bar opaque.") }
      }
      if style == .glass {
        Section {
          ClaritySlider(stored: storedClarity, draft: $clarityDraft) { services.set(.glassClarity, to: .number($0.value)) }
            .disabled(reduceTransparency)
        } header: {
          Text("Glass")
        }
      }
      Section {
        Toggle(String(localized: "Match Bar to Page"), isOn: services.binding(.barMatchesPage))
        Picker(String(localized: "Bar Tint"), selection: services.choiceBinding(.barTint, as: BarTint.self)) {
          ForEach(BarTint.allCases) { Text($0.title).tag($0) }
        }
        .pickerStyle(.menu)
        .tint(.secondary)
        Toggle(String(localized: "Tint New Tab Menu"), isOn: services.binding(.tintNewTabMenu))
      }
      Section {
        Picker(String(localized: "Light or Dark"), selection: Binding(
          get: { SchemeChoice.shown(services.choice(.schemeChoice, as: SchemeChoice.self), syncs: services.offers.sync) },
          set: { services.setChoice(.schemeChoice, $0) }
        )) {
          ForEach(SchemeChoice.offered(syncs: services.offers.sync)) { Text($0.title).tag($0) }
        }
        .pickerStyle(.inline)
        .labelsHidden()
      } header: {
        Text("Light or Dark")
      }
      if services.offers.appIcons {
        Section {
          NavigationLink(value: SettingsPage.appIcon) {
            LabeledContent(String(localized: "App Icon"), value: services.appIcon.summary)
          }
        }
      }
    }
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
          .foregroundStyle(.secondary)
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
      .font(.footnote)
      .foregroundStyle(.secondary)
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
  let selected: SpacePreset?
  let pick: (SpacePreset) -> Void

  var body: some View {
    let presets = SpacePreset.allCases
    Grid(horizontalSpacing: 0, verticalSpacing: 4) {
      GridRow {
        ForEach(presets.prefix(5), id: \.self) { swatch($0) }
      }
      GridRow {
        ForEach(presets.dropFirst(5), id: \.self) { swatch($0) }
      }
    }
    .padding(.vertical, 4)
    .sensoryFeedback(.selection, trigger: selected)
  }

  private func swatch(_ preset: SpacePreset) -> some View {
    Button { pick(preset) } label: {
      Swatch(fill: AnyShapeStyle(RGBA(preset.swatch).color), ring: RGBA(preset.swatch).color, isSelected: (selected ?? .plum) == preset)
        .frame(maxWidth: .infinity)
    }
    .buttonStyle(.plain)
    .accessibilityLabel(Text(preset.name))
    .accessibilityAddTraits((selected ?? .plum) == preset ? .isSelected : [])
  }
}

struct Swatch: View {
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
      .frame(minHeight: 44)
      .contentShape(.rect)
      .animation(Motion.snap.animation, value: isSelected)
  }
}

struct StylePictures: View {
  let selected: InterfaceStyle
  let look: SpaceLook
  let pick: (InterfaceStyle) -> Void

  var body: some View {
    HStack(spacing: 16) {
      ForEach(InterfaceStyle.allCases) { style in
        Button { pick(style) } label: {
          VStack(spacing: 8) {
            StyleThumb(style: style, look: look)
              .frame(height: 96)
              .clipShape(.rect(cornerRadius: 12, style: .continuous))
              .overlay {
                RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(.separator, lineWidth: 0.5)
              }
              .padding(3)
              .overlay {
                if selected == style {
                  RoundedRectangle(cornerRadius: 15, style: .continuous).strokeBorder(RGBA(SpaceInk.accent(for: look, dark: false).ink).color, lineWidth: 2.5)
                }
              }
            Text(style.title).font(.subheadline)
            ZStack {
              if selected == style {
                Circle().fill(.tint)
                Image(systemName: "checkmark").font(.system(size: 13, weight: .bold)).foregroundStyle(.white)
              } else {
                Circle().strokeBorder(.tertiary, lineWidth: 1.5)
              }
            }
            .frame(width: 22, height: 22)
          }
          .frame(maxWidth: .infinity)
          .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(Text(style.title))
        .accessibilityAddTraits(selected == style ? [.isSelected, .isButton] : .isButton)
      }
    }
    .padding(.vertical, 8)
    .sensoryFeedback(.selection, trigger: selected)
  }
}

struct StyleThumb: View {
  let style: InterfaceStyle
  let look: SpaceLook

  var body: some View {
    VStack(spacing: 0) {
      VStack(alignment: .leading, spacing: 5) {
        Capsule().fill(Color(white: 0.85)).frame(width: 70, height: 6)
        Capsule().fill(RGBA(look.swatch).color.opacity(0.45)).frame(width: 90, height: 6)
        Capsule().fill(Color(white: 0.3)).frame(width: 75, height: 6)
      }
      .padding(10)
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
      .background(Color(white: 0.11))
      Capsule()
        .fill(style == .glass ? RGBA(look.swatch).color.mix(with: .black, by: 0.4) : Color(white: 0.17))
        .frame(height: 20)
        .padding(.horizontal, 8)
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
    let page = pageDark ? Color(white: 0.11) : Color.white
    let ink = pageDark ? Color.white : Color.black
    VStack(spacing: 0) {
      VStack(alignment: .leading, spacing: 10) {
        Capsule().fill(ink.opacity(0.85)).frame(width: 170, height: 13)
        Rectangle().fill(ink.opacity(0.14)).frame(height: 1)
        Capsule().fill(ink.opacity(0.16)).frame(width: 270, height: 8)
        Capsule().fill(RGBA(look.swatch).color.opacity(0.45)).frame(width: 290, height: 8)
        Capsule().fill(ink.opacity(0.16)).frame(width: 215, height: 8)
      }
      .padding(16)
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
      .background(page)
      MiniBar(style: style, clarity: clarity, tint: RGBA(look.swatch).color, dark: matchesPage ? pageDark : colorScheme == .dark)
        .padding(12)
        .frame(height: 72)
        .frame(maxWidth: .infinity)
        .background(RGBA(look.swatch).color)
    }
    .frame(height: 184)
    .clipShape(.rect(cornerRadius: 16, style: .continuous))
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
    HStack(spacing: 8) {
      circle("chevron.left")
      HStack(spacing: 6) {
        Image(systemName: "lock.fill").font(.system(size: 10))
        Text(verbatim: "ardia.dev").font(.system(size: 17))
        Spacer(minLength: 0)
        Image(systemName: "ellipsis").font(.system(size: 13))
      }
      .padding(.horizontal, 12)
      .frame(height: 46)
      .background { surface(Capsule()) }
      circle("plus")
    }
    .foregroundStyle(dark ? .white : .black)
    .environment(\.colorScheme, dark ? .dark : .light)
  }

  private func circle(_ systemImage: String) -> some View {
    Image(systemName: systemImage)
      .font(.system(size: 14, weight: .medium))
      .frame(width: 46, height: 46)
      .background { surface(Circle()) }
  }

  @ViewBuilder
  private func surface(_ shape: some Shape) -> some View {
    switch style {
    case .glass:
      Color.clear
        .glassEffect(clarity.glass.tint(tint.opacity(0.35)), in: shape)
        .overlay {
          if !reduceTransparency { shape.fill(clarity.veilColor(dark: dark)) }
        }
    case .classic:
      shape.fill(dark ? Color(white: 0.17) : Color(white: 0.96))
    }
  }
}

struct AppIconPage: View {
  let services: any SettingsServices
  @Environment(\.settingsActions) private var actions
  @Environment(\.dynamicTypeSize) private var dynamicTypeSize
  @State private var style: AppIcon.Style?
  @State private var chosen: AppIcon?

  var body: some View {
    let current = chosen ?? services.appIcon
    let shownStyle = style ?? current.style
    let columns = dynamicTypeSize.isAccessibilitySize ? 2 : 4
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
        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: Spacing.small, alignment: .top), count: columns), spacing: Spacing.medium) {
          ForEach(AppIcon.choices(in: shownStyle)) { icon in
            AppIconChoiceButton(icon: icon, isSelected: icon == current) { choose(icon) }
          }
        }
        .padding(.vertical, Spacing.small)
      }
    }
    .sensoryFeedback(.selection, trigger: current)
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
  let icon: AppIcon
  let isSelected: Bool
  let action: () -> Void
  @ScaledMetric(relativeTo: .body) private var side: CGFloat = 60

  private static let ringGap: CGFloat = 4

  private func artwork(tile: CGFloat) -> some View {
    let inner = RoundedRectangle(cornerRadius: tile * 0.225, style: .continuous)
    let outer = RoundedRectangle(cornerRadius: tile * 0.225 + Self.ringGap, style: .continuous)
    return Image(icon.previewName)
      .resizable()
      .interpolation(.high)
      .frame(width: tile, height: tile)
      .clipShape(inner)
      .overlay { inner.strokeBorder(.separator, lineWidth: 0.5) }
      .padding(Self.ringGap)
      .overlay { outer.strokeBorder(.tint, lineWidth: 2.5).opacity(isSelected ? 1 : 0) }
      .animation(.snappy(duration: 0.2), value: isSelected)
  }

  var body: some View {
    let tile = min(side, 96)
    Button(action: action) {
      VStack(spacing: Spacing.tight) {
        artwork(tile: tile)
        Text(icon.artwork.title)
          .font(.footnote)
          .foregroundStyle(isSelected ? AnyShapeStyle(.primary) : AnyShapeStyle(.secondary))
          .multilineTextAlignment(.center)
      }
      .frame(maxWidth: .infinity)
      .contentShape(.rect)
    }
    .buttonStyle(.plain)
    .accessibilityLabel(Text(icon.summary))
    .accessibilityAddTraits(isSelected ? .isSelected : [])
  }
}
#endif
