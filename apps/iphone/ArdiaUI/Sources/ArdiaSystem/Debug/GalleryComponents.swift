import ArdiaDesign
import SwiftUI

struct GalleryComponents: View {
  let preset: SpacePreset
  let clarity: GlassClarity
  @State private var isSyncing = false
  @State private var blocksTrackers = true
  @State private var autoplay = false
  @State private var presses = 0

  static func sample(for kind: ButtonKind) -> String {
    switch kind {
    case .primary: "Save"
    case .secondary: "Cancel"
    case .destructive: "Delete"
    case .borderless: "Edit"
    }
  }

  var body: some View {
    VStack(alignment: .leading, spacing: Spacing.large) {
      buttons
      pressStyles
      toggles
      badges
      capsules
      rows
    }
  }

  private var buttons: some View {
    GalleryCard("Buttons", detail: "Enabled, Disabled and Loading keep the same size") {
      Grid(horizontalSpacing: Spacing.tight, verticalSpacing: Spacing.small) {
        GridRow {
          ForEach(["Enabled", "Disabled", "Loading"], id: \.self) { title in
            Text(verbatim: title).textRole(.caption).foregroundStyle(SemanticColor.supporting.scheme.style)
          }
        }
        ForEach(ButtonKind.allCases, id: \.self) { kind in
          GridRow {
            Button(Self.sample(for: kind)) { presses += 1 }
              .buttonStyle(.ardia(kind, fullWidth: true))
            Button(Self.sample(for: kind)) { presses += 1 }
              .buttonStyle(.ardia(kind, fullWidth: true))
              .disabled(true)
            Button(Self.sample(for: kind)) { presses += 1 }
              .buttonStyle(.ardia(kind, fullWidth: true))
              .loading(true)
          }
        }
      }
      Button("Sync Now") {
        isSyncing = true
        Task {
          try? await Task.sleep(for: .seconds(2))
          isSyncing = false
        }
      }
      .buttonStyle(.ardia(.primary, fullWidth: true))
      .loading(isSyncing)
      .accessibilityIdentifier("gallery-sync-now")
      Text(verbatim: "Activations: \(presses)")
        .textRole(.caption)
        .foregroundStyle(SemanticColor.supporting.scheme.style)
    }
  }

  private var pressStyles: some View {
    GalleryCard("Press styles", detail: "Glyph on glass, filled and row") {
      GalleryStage(preset: preset) {
        HStack(spacing: Spacing.large) {
          glassGlyph("plus", label: "New Tab", loading: false)
          glassGlyph("square.on.square", label: "Tabs", loading: false)
          glassGlyph("arrow.clockwise", label: "Reload", loading: true)
        }
      }
    }
  }

  private func glassGlyph(_ symbol: String, label: String, loading: Bool) -> some View {
    Button(label, systemImage: symbol) { presses += 1 }
      .labelStyle(.iconOnly)
      .textRole(.title)
      .foregroundStyle(ColorRoles.barInk.style)
      .frame(width: BarInsets.control, height: BarInsets.control)
      .buttonStyle(.ardiaGlyphOnGlass)
      .clarityGlass(GlassTokens.glass(clarity: clarity, interactive: true, tint: nil, incognito: false), clarity: clarity, in: .circle)
      .loading(loading)
  }

  private var toggles: some View {
    GalleryCard("Toggles") {
      Toggle("Block Trackers", isOn: $blocksTrackers).tint(ColorRoles.settingsSwitchTint)
      Toggle("Autoplay Videos", isOn: $autoplay).tint(ColorRoles.settingsSwitchTint)
      Toggle("Unavailable", isOn: .constant(true)).tint(ColorRoles.settingsSwitchTint).disabled(true)
    }
    .textRole(.body)
  }

  private var badges: some View {
    GalleryCard("Badges") {
      HStack(spacing: Spacing.tight) {
        ForEach(BadgeTone.allCases, id: \.self) { tone in
          ArdiaBadge(tone.title, tone: tone)
        }
      }
      HStack(spacing: Spacing.tight) {
        ArdiaBadge("3", tone: .accent)
        ArdiaBadge("New", tone: .success)
        ArdiaBadge("Private")
      }
    }
  }

  private var capsules: some View {
    GalleryCard("Capsules", detail: "Glass bar and suggestion chips") {
      GalleryStage(preset: preset) {
        VStack {
          Spacer(minLength: 0)
          GlassBarSample(preset: preset, clarity: clarity)
        }
      }
      ScrollView(.horizontal) {
        HStack(spacing: Spacing.tight) {
          ForEach(["Weather", "Lisbon trip", "Swift 6"], id: \.self) { chip in
            Button(chip, systemImage: "magnifyingglass") { presses += 1 }
              .textRole(.supporting)
              .padding(.horizontal, Spacing.small)
              .frame(minHeight: HitTarget.minimum)
              .background(SemanticColor.rest.scheme.style, in: .capsule)
              .foregroundStyle(SemanticColor.text.scheme.style)
              .buttonStyle(.ardiaFilled)
          }
        }
      }
      .scrollIndicators(.hidden)
    }
  }

  private var rows: some View {
    GalleryCard("Rows") {
      VStack(spacing: 0) {
        GalleryRow(symbol: "clock", tint: SettingsTint.blue, title: "History", value: nil) { presses += 1 }
        Divider().padding(.leading, SettingsIconTile.side + Spacing.small)
        GalleryRow(symbol: "book", tint: SettingsTint.orange, title: "Bookmarks", value: "24") { presses += 1 }
        Divider().padding(.leading, SettingsIconTile.side + Spacing.small)
        GalleryRow(symbol: "arrow.down.circle", tint: SettingsTint.green, title: "Downloads", value: nil) { presses += 1 }
          .loading(true)
      }
    }
  }
}

struct GalleryRow: View {
  let symbol: String
  let tint: RGB
  let title: String
  let value: String?
  let action: () -> Void

  var body: some View {
    Button(action: action) {
      HStack(spacing: Spacing.small) {
        SettingsIconTile(systemImage: symbol, tint: tint)
        Text(title).textRole(.body).foregroundStyle(SemanticColor.text.scheme.style)
        Spacer(minLength: 0)
        if let value {
          Text(value).textRole(.body).foregroundStyle(SemanticColor.supporting.scheme.style)
        }
        Image(systemName: "chevron.right")
          .textRole(.supporting)
          .foregroundStyle(ColorRoles.tertiaryInk.style)
      }
      .frame(minHeight: HitTarget.minimum)
    }
    .buttonStyle(.ardiaRow)
  }
}
