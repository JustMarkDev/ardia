import ArdiaDesign
import SwiftUI

struct GalleryPatterns: View {
  let preset: SpacePreset
  let clarity: GlassClarity
  @State private var syncsTabs = true
  @State private var isDeleting = false
  @State private var deleteRun = 0

  var body: some View {
    VStack(alignment: .leading, spacing: Spacing.large) {
      settingsGroup
      confirmation
      emptyState
      toast
      searchOnGlass
    }
  }

  private var settingsGroup: some View {
    GalleryCard("Settings group", detail: "Grouped rows with a footer") {
      VStack(spacing: 0) {
        GalleryRow(symbol: "gearshape.fill", tint: SettingsTint.neutral, title: "General", value: nil) {}
        Divider().padding(.leading, SettingsIconTile.side + Spacing.small)
        Toggle(isOn: $syncsTabs) {
          HStack(spacing: Spacing.small) {
            SettingsIconTile(systemImage: "laptopcomputer.and.iphone", tint: SettingsTint.indigo)
            Text("Sync Tabs").textRole(.body)
          }
        }
        .tint(ColorRoles.settingsSwitchTint)
        .frame(minHeight: HitTarget.minimum)
      }
      Text("Tabs you open on this iPhone appear on your Mac.")
        .textRole(.caption)
        .foregroundStyle(SemanticColor.supporting.scheme.style)
    }
  }

  private var confirmation: some View {
    GalleryCard("Confirmation", detail: "Destructive action with a busy state") {
      Text("Delete 12 Archived Tabs?").textRole(.heading)
      Text("This can’t be undone.").textRole(.body).foregroundStyle(SemanticColor.supporting.scheme.style)
      HStack(spacing: Spacing.tight) {
        Button("Cancel") {
          deleteRun += 1
          isDeleting = false
        }
          .buttonStyle(.ardia(.secondary, fullWidth: true))
        Button("Delete") {
          deleteRun += 1
          let run = deleteRun
          isDeleting = true
          Task {
            try? await Task.sleep(for: .seconds(2))
            guard run == deleteRun else { return }
            isDeleting = false
          }
        }
        .buttonStyle(.ardia(.destructive, fullWidth: true))
        .loading(isDeleting)
      }
    }
  }

  private var emptyState: some View {
    GalleryCard("Empty state") {
      VStack(spacing: Spacing.tight) {
        Image(systemName: "tray")
          .textRole(.hero)
          .foregroundStyle(SemanticColor.icon.scheme.style)
        Text("No Downloads").textRole(.heading)
        Text("Files you download appear here.")
          .textRole(.supporting)
          .foregroundStyle(SemanticColor.supporting.scheme.style)
        Button("Browse the Web") {}
          .buttonStyle(.ardia(.borderless))
      }
      .frame(maxWidth: .infinity)
      .padding(.vertical, Spacing.medium)
    }
  }

  private var toast: some View {
    GalleryCard("Toast") {
      HStack(spacing: ToastTokens.spacing) {
        Image(systemName: "checkmark")
          .textRole(.label)
          .frame(width: ToastTokens.tileSide, height: ToastTokens.tileSide)
          .background(ToastTokens.neutralTile.style, in: .rect(cornerRadius: ToastTokens.innerCorner(ToastTokens.minimumCorner), style: .continuous))
        VStack(alignment: .leading, spacing: ToastTokens.textSpacing) {
          Text("Sent to MacBook Pro").textRole(.label)
          Text("Lisbon - Wikipedia").textRole(.caption).foregroundStyle(SemanticColor.supporting.scheme.style)
        }
        Spacer(minLength: 0)
        Button("Undo") {}
          .buttonStyle(.ardia(.borderless))
      }
      .padding(ToastTokens.padding)
      .frame(minHeight: ToastTokens.minHeight)
      .background(ToastTokens.plate.style, in: .rect(cornerRadius: ToastTokens.minimumCorner, style: .continuous))
      .overlay {
        RoundedRectangle(cornerRadius: ToastTokens.minimumCorner, style: .continuous)
          .strokeBorder(ToastTokens.border.style, lineWidth: 1)
      }
      .shadow(color: ToastTokens.shadow.color, radius: ToastTokens.shadowRadius, y: ToastTokens.shadowY)
    }
  }

  private var searchOnGlass: some View {
    GalleryCard("Search on glass", detail: "Field capsule over the Space gradient") {
      GalleryStage(preset: preset) {
        HStack(spacing: Spacing.tight) {
          Image(systemName: "magnifyingglass")
          Text("Search or enter address")
            .fixedFont(.barHost)
            .foregroundStyle(ColorRoles.barSecondaryInk.style)
          Spacer(minLength: 0)
          Image(systemName: "mic.fill")
        }
        .foregroundStyle(ColorRoles.barInk.style)
        .padding(.horizontal, Spacing.page)
        .frame(minHeight: BarInsets.control)
        .clarityGlass(GlassTokens.glass(clarity: clarity, interactive: false, tint: nil, incognito: false), clarity: clarity, in: .capsule)
        .accessibilityElement(children: .combine)
      }
    }
  }
}
