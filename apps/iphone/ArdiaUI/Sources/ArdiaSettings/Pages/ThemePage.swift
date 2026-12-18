#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct ThemePage: View {
  let services: any SettingsServices
  @Environment(AppModel.self) private var model
  @Environment(\.colorScheme) private var scheme
  @State private var draft: SavedTheme?
  @State private var selected = 0

  var body: some View {
    let dark = scheme == .dark
    let locked = services.themeLocked
    let theme = draft ?? (locked ? services.macTheme(dark) : nil) ?? services.startingTheme(shown: model.spaceLook, dark: dark)
    let stops = theme?.stops ?? []
    let index = min(selected, max(stops.count - 1, 0))
    Form {
      Section {
        ThemePreview(look: model.spaceLook, drawing: locked ? model.spaceLook.theme(dark: dark) : theme?.drawing, dark: dark)
          .listRowInsets(EdgeInsets())
          .accessibilityIdentifier("themePreview")
      } footer: {
        if locked { Text("Following your Mac’s theme.").textRole(.tiny) }
      }
      if locked {
        Section {
          SettingsActionRow(title: String(localized: "Stop matching to edit"), systemImage: "paintbrush.fill") { services.stopMatching(shown: model.spaceLook) }
        }
      }
      if let theme {
        Group {
          Section {
            ThemePad(stops: stops, selected: $selected) { apply($0, settle: $1, to: theme, dark: dark) }
              .padding(.vertical, Spacing.small)
            VStack(alignment: .leading, spacing: Spacing.tight) {
              Text("Brightness")
              Slider(
                value: Binding(get: { stops.indices.contains(index) ? stops[index].lightness : 0.5 }, set: { apply(.stopLightness(index, $0), settle: false, to: theme, dark: dark) }),
                in: 0...1
              ) {
                Text("Brightness")
              } onEditingChanged: { editing in
                if !editing { commit() }
              }
            }
            HStack(spacing: Spacing.small) {
              Text("\(stops.count) of \(ThemeChoice.maxStops) colors").foregroundStyle(SemanticColor.supporting.scheme.style).frame(maxWidth: .infinity, alignment: .leading)
              stepper("minus", label: String(localized: "Remove Color"), enabled: stops.count > 1) {
                apply(.removeStop(index), settle: true, to: theme, dark: dark)
                selected = max(0, index - 1)
              }
              stepper("plus", label: String(localized: "Add Color"), enabled: stops.count < ThemeChoice.maxStops) {
                apply(.addStop, settle: true, to: theme, dark: dark)
                selected = stops.count
              }
            }
            LabeledContent(String(localized: "Direction")) {
              HStack(spacing: Spacing.small) {
                Text("\(Int(theme.angle.rounded()))°").monospacedDigit().foregroundStyle(SemanticColor.supporting.scheme.style)
                DirectionDial(angle: theme.angle) { apply(.angle($0), settle: $1, to: theme, dark: dark) }
              }
            }
            Picker(selection: Binding(get: { theme.mode }, set: { apply(.mode($0), settle: true, to: theme, dark: dark) })) {
              ForEach(ThemeMode.allCases) { Text($0.title).tag($0) }
            } label: {
              TileLabel(title: String(localized: "Mode"), systemImage: "circle.lefthalf.filled", tint: SettingsTint.indigo)
            }
            .pickerStyle(.menu)
          } header: {
            Text("Colors")
          } footer: {
            if let editsDark = theme.editsDark {
              Text(editsDark ? "Separate light and dark looks. Editing keeps the dark one." : "Separate light and dark looks. Editing keeps the light one.")
                .textRole(.tiny)
            } else if theme.keptReadable {
              Text(dark ? "Kept dark so text stays readable." : "Kept light so text stays readable.")
                .textRole(.tiny)
            }
          }
          Section(String(localized: "Effects")) {
            ThemeSlider(title: String(localized: "Intensity"), value: theme.intensity) { apply(.intensity($0), settle: $1, to: theme, dark: dark) }
            ThemeSlider(title: String(localized: "Pass-Through Blur"), value: theme.translucency) { apply(.translucency($0), settle: $1, to: theme, dark: dark) }
            ThemeSlider(title: String(localized: "Noise"), value: theme.grain) { apply(.grain($0), settle: $1, to: theme, dark: dark) }
            Picker(selection: Binding(get: { theme.texture }, set: { apply(.texture($0), settle: true, to: theme, dark: dark) })) {
              ForEach(ThemeTexture.allCases) { Text($0.title).tag($0) }
            } label: {
              TileLabel(title: String(localized: "Texture"), systemImage: "square.grid.3x3.fill", tint: SettingsTint.purple)
            }
            .pickerStyle(.menu)
          }
        }
        .disabled(locked)
        .opacity(locked ? 0.4 : 1)
      }
    }
    .onChange(of: scheme) { draft = nil }
    .settingsChrome(SettingsPage.theme.title)
  }

  private func stepper(_ symbol: String, label: String, enabled: Bool, action: @escaping () -> Void) -> some View {
    Button(action: action) {
      Image(systemName: symbol)
        .font(.system(size: TextRole.caption.referenceSize, weight: .semibold))
        .foregroundStyle(SemanticColor.accent.scheme.style)
        .frame(width: 28, height: 28)
        .background(SemanticColor.rest.color, in: .circle)
        .frame(width: HitTarget.minimum, height: HitTarget.minimum)
    }
    .buttonStyle(.ardiaFilled)
    .opacity(enabled ? 1 : LoadingPresentation.disabledOpacity)
    .disabled(!enabled)
    .accessibilityLabel(Text(label))
  }

  private func apply(_ change: ThemeChange, settle: Bool, to theme: SavedTheme, dark: Bool) {
    guard !services.themeLocked, let next = services.themes?.edit((draft ?? theme).json, change, dark: dark) else { return }
    draft = next
    if settle { commit() }
  }

  private func commit() {
    guard let saved = draft else { return }
    services.saveTheme(saved.json, for: services.editedChoice(shown: model.spaceLook))
    draft = nil
  }
}

struct ThemePreview: View {
  let look: SpaceLook
  let drawing: ThemeDrawing?
  let dark: Bool

  var body: some View {
    Group {
      if let drawing {
        ThemeDrawingView(drawing: drawing)
      } else {
        GeometryReader { proxy in
          let points = SpaceInk.diagonalPoints(for: proxy.size)
          LinearGradient(
            colors: SpaceInk.startGradient(for: look, dark: dark, incognito: false).map { RGBA($0).color }, startPoint: points.start,
            endPoint: points.end)
        }
      }
    }
    .frame(height: 120)
    .accessibilityHidden(true)
  }
}

struct ThemeSlider: View {
  let title: String
  let value: Double
  let change: (Double, Bool) -> Void
  @State private var shown: Double?

  var body: some View {
    let current = shown ?? value
    VStack(spacing: Spacing.tight) {
      HStack {
        Text(title)
        Spacer(minLength: Spacing.small)
        Text(current, format: .percent.precision(.fractionLength(0))).monospacedDigit().foregroundStyle(SemanticColor.supporting.scheme.style)
      }
      .accessibilityHidden(true)
      Slider(value: Binding(get: { current }, set: { shown = $0; change($0, false) }), in: 0...1) {
        Text(title)
      } onEditingChanged: { editing in
        guard !editing else { return }
        change(shown ?? value, true)
        shown = nil
      }
    }
  }
}

struct ThemePad: View {
  let stops: [ThemeStop]
  @Binding var selected: Int
  let change: (ThemeChange, Bool) -> Void
  @State private var dragging: Int?

  private static let hues = stride(from: 0.0, through: 1.0, by: 1.0 / 12).map { RGBA(HSL(hue: $0.truncatingRemainder(dividingBy: 1), saturation: 1, lightness: 0.6).rgb).color }
  private static let knob: CGFloat = 28
  private static let turn = Double.pi / 12

  var body: some View {
    let count = stops.count
    GeometryReader { proxy in
      let side = min(proxy.size.width, proxy.size.height)
      ZStack {
        Circle().fill(AngularGradient(colors: Self.hues, center: .center))
        Circle().fill(RadialGradient(colors: [ColorRoles.themePadCenter.color, ColorRoles.themePadCenter.color.opacity(0)], center: .center, startRadius: 0, endRadius: side / 2))
        ForEach(0..<count, id: \.self) { index in
          Circle()
            .fill(RGBA(stops[index].color).color)
            .overlay { Circle().strokeBorder(.white, lineWidth: index == selected ? 3 : 1.5) }
            .shadow(color: .black.opacity(0.3), radius: 2, y: 1)
            .frame(width: Self.knob, height: Self.knob)
            .scaleEffect(index == selected ? 1.15 : 1)
            .position(x: stops[index].x * side, y: stops[index].y * side)
        }
      }
      .frame(width: side, height: side)
      .contentShape(.rect)
      .gesture(
        DragGesture(minimumDistance: 0)
          .onChanged { drag in
            if dragging == nil {
              let hit = (0..<count).min { distance(stops[$0], drag.startLocation, side) < distance(stops[$1], drag.startLocation, side) }
              dragging = hit.flatMap { distance(stops[$0], drag.startLocation, side) <= Self.knob ? $0 : nil } ?? selected
              selected = dragging ?? selected
            }
            move(drag.location, side: side, settle: false)
          }
          .onEnded { drag in
            move(drag.location, side: side, settle: true)
            dragging = nil
          }
      )
      .frame(maxWidth: .infinity)
    }
    .aspectRatio(1, contentMode: .fit)
    .frame(maxWidth: 240)
    .frame(maxWidth: .infinity)
    .accessibilityElement()
    .accessibilityLabel(Text("Color \(selected + 1)"))
    .accessibilityValue(Text(stops.indices.contains(selected) ? stops[selected].color.hexString : ""))
    .accessibilityAdjustableAction { direction in
      guard stops.indices.contains(selected) else { return }
      let point = stops[selected]
      let angle = atan2(point.y - 0.5, point.x - 0.5) + (direction == .increment ? Self.turn : -Self.turn)
      let radius = max(0.3, hypot(point.x - 0.5, point.y - 0.5))
      change(.stopAt(selected, x: 0.5 + radius * cos(angle), y: 0.5 + radius * sin(angle)), true)
    }
    .accessibilityIdentifier("themePad")
  }

  private func distance(_ stop: ThemeStop, _ location: CGPoint, _ side: CGFloat) -> CGFloat {
    hypot(stop.x * side - location.x, stop.y * side - location.y)
  }

  private func move(_ location: CGPoint, side: CGFloat, settle: Bool) {
    guard let index = dragging, side > 0 else { return }
    let dx = min(max(location.x / side, 0), 1) - 0.5
    let dy = min(max(location.y / side, 0), 1) - 0.5
    let scale = min(1, 0.5 / max(hypot(dx, dy), .ulpOfOne))
    change(.stopAt(index, x: 0.5 + dx * scale, y: 0.5 + dy * scale), settle)
  }
}

struct DirectionDial: View {
  let angle: Double
  let change: (Double, Bool) -> Void

  private static let side: CGFloat = 36

  var body: some View {
    ZStack {
      Circle().strokeBorder(.tertiary, lineWidth: 1.5)
      Capsule()
        .fill(.tint)
        .frame(width: 2.5, height: Self.side / 2 - 4)
        .offset(y: -(Self.side / 4 - 2))
        .rotationEffect(.degrees(angle))
    }
    .frame(width: Self.side, height: Self.side)
    .contentShape(.circle)
    .gesture(
      DragGesture(minimumDistance: 0)
        .onChanged { change(degrees($0.location), false) }
        .onEnded { change(degrees($0.location), true) }
    )
    .accessibilityElement()
    .accessibilityLabel(Text("Direction"))
    .accessibilityValue(Text("\(Int(angle.rounded()))°"))
    .accessibilityAdjustableAction { direction in
      change(angle + (direction == .increment ? 15 : -15), true)
    }
  }

  private func degrees(_ location: CGPoint) -> Double {
    let dx = location.x - Self.side / 2
    let dy = location.y - Self.side / 2
    let degrees = atan2(dx, -dy) * 180 / .pi
    return degrees < 0 ? degrees + 360 : degrees
  }
}
#endif
