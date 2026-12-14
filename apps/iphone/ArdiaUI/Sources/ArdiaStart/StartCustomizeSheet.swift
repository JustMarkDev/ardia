import ArdiaDesign
import ArdiaShell
import SwiftUI

struct StartCustomizeSheet: View {
  let store: StartPreferencesStore
  let spaceLook: SpaceLook

  @Environment(\.dismiss) private var dismiss
  @Environment(\.colorScheme) private var scheme
  @ScaledMetric(relativeTo: .caption) private var swatch: CGFloat = StartShelfLayout.tileSide

  var body: some View {
    NavigationStack {
      Form {
        Section {
          ForEach(StartSection.allCases) { section in
            Toggle(isOn: shown(section)) {
              Label(section.title, systemImage: section.systemImage)
            }
          }
        } header: {
          Text("Sections")
        } footer: {
          Text("Sections stay hidden in Incognito and while you search.")
        }
        Section {
          LazyVGrid(columns: [GridItem(.adaptive(minimum: swatch), spacing: Spacing.small)], spacing: Spacing.small) {
            ForEach(StartBackdrop.curated, id: \.self) { backdrop in
              swatchButton(backdrop)
            }
          }
          .padding(.vertical, Spacing.tight)
        } header: {
          Text("Background")
        } footer: {
          Text("Space follows the colors of the Space you’re in.")
        }
        Section {
          Button("Reset to Default") {
            withAnimation(Motion.snap.animation) { store.reset() }
          }
          .disabled(store.preferences == .standard)
        }
      }
      .navigationTitle(Text("Customize Start Page"))
      .toolbar {
        ToolbarItem(placement: .confirmationAction) {
          Button("Done") { dismiss() }
            .fontWeight(.semibold)
        }
      }
    }
    .presentationDetents([.medium, .large])
  }

  private func shown(_ section: StartSection) -> Binding<Bool> {
    Binding(
      get: { store.preferences.shows(section) },
      set: { shown in withAnimation(Motion.snap.animation) { store.set(section, shown: shown) } }
    )
  }

  private func swatchButton(_ backdrop: StartBackdrop) -> some View {
    let selected = store.preferences.backdrop == backdrop
    let shape = RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
    return Button {
      withAnimation(Motion.snap.animation) { store.setBackdrop(backdrop) }
    } label: {
      VStack(spacing: Spacing.hairline) {
        SpaceGradient(look: backdrop.look(space: spaceLook), incognito: false, dark: scheme == .dark)
          .frame(height: swatch)
          .clipShape(shape)
          .overlay {
            shape.strokeBorder(selected ? AnyShapeStyle(.tint) : AnyShapeStyle(.separator), lineWidth: selected ? Spacing.scale[2] : Spacing.scale[1])
          }
          .overlay {
            if backdrop == .space {
              Image(systemName: "square.stack.3d.up")
                .textRole(.caption)
                .foregroundStyle(.primary)
                .padding(Spacing.hairline)
                .background(.thinMaterial, in: .circle)
            }
          }
        Text(backdrop.title)
          .textRole(.tiny)
          .foregroundStyle(selected ? .primary : .secondary)
          .lineLimit(1)
      }
    }
    .buttonStyle(.ardiaFilled)
    .accessibilityLabel(Text(backdrop.title))
    .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
  }
}
