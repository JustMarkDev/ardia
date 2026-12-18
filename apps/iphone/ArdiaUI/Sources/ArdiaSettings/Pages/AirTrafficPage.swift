#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct AirTrafficPage: View {
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(AppModel.self) private var model
  @Environment(\.spaceDirectory) private var spaceDirectory
  @State private var fallback = AirTrafficStore(defaults: UserDefaults(suiteName: "ardia.airTraffic.preview") ?? .standard)
  @State private var editing: AirTrafficDraft?

  private var store: AirTrafficStore { model.airTraffic ?? fallback }
  private var spaces: [SpaceEntry] { spaceDirectory?.spaces ?? [] }

  var body: some View {
    let rules = store.rules
    Form {
      SettingsHeroView(
        title: SettingsPage.airTraffic.title,
        subtitle: StatusLine(String(localized: "Open links from other apps in a Space or in Incognito.")),
        systemImage: "airplane",
        tint: SettingsTiles.color("deepBlue")
      ) {
        EmptyView()
      }
      Section {
        if rules.isEmpty {
          Text("Without rules, links open in your current Space.")
            .textRole(.tiny)
            .foregroundStyle(SemanticColor.supporting.scheme.style)
        } else {
          ForEach(rules) { rule in
            AirTrafficRuleRow(rule: rule, targetTitle: AirTrafficCopy.targetTitle(rule.target, spaces: spaces)) {
              editing = AirTrafficDraft(rule: rule)
            } toggle: {
              store.setEnabled(id: rule.id, !rule.enabled)
            } delete: {
              withAnimation(reduceMotion ? nil : Motion.snap.animation) { store.remove(ids: [rule.id]) }
            }
          }
          .onMove { store.move(fromOffsets: $0, toOffset: $1) }
          .onDelete { offsets in withAnimation(reduceMotion ? nil : Motion.snap.animation) { store.remove(atOffsets: offsets) } }
        }
      } header: {
        Text("Rules")
      } footer: {
        Text("The first matching rule applies. Drag to reorder. \(AirTrafficCopy.countLine(rules.count))")
          .textRole(.tiny)
      }
      Section {
        SettingsActionRow(title: String(localized: "Add Rule"), systemImage: "plus") {
          editing = AirTrafficDraft(newRuleTargeting: AirTrafficCopy.defaultTarget(spaces: spaces))
        }
        .disabled(!store.canAdd)
      } footer: {
        if spaces.isEmpty {
          Text("Sync with your Mac to send links to its Spaces.")
            .textRole(.tiny)
        }
      }
    }
    .settingsChrome(SettingsPage.airTraffic.title, hero: true)
    .toolbar {
      if !rules.isEmpty {
        ToolbarItem(placement: .topBarTrailing) { EditButton() }
      }
    }
    .sheet(item: $editing) { draft in
      AirTrafficRuleEditor(draft: draft, spaces: spaces, store: store)
    }
  }
}

struct AirTrafficRuleRow: View {
  let rule: AirTrafficRule
  let targetTitle: String
  let edit: () -> Void
  let toggle: () -> Void
  let delete: () -> Void

  var body: some View {
    Button(action: edit) {
      HStack(spacing: Spacing.small) {
        TileLabel(
          title: rule.condition.summary, systemImage: AirTrafficCopy.targetSymbol(rule.target),
          tint: rule.enabled ? SettingsTint.deepBlue : SettingsTint.neutral, detail: String(localized: "Open in \(targetTitle)")
        )
        .foregroundStyle((rule.enabled ? SemanticColor.text : .supporting).scheme.style)
        .frame(maxWidth: .infinity, alignment: .leading)
        if !rule.enabled {
          Text("Off")
            .textRole(.caption)
            .foregroundStyle(SemanticColor.supporting.scheme.style)
        }
      }
      .contentShape(.rect)
    }
    .buttonStyle(.ardiaRow)
    .accessibilityElement(children: .combine)
    .accessibilityAction(named: Text(rule.enabled ? "Turn Off" : "Turn On"), toggle)
    .swipeActions(edge: .leading, allowsFullSwipe: true) {
      Button(rule.enabled ? String(localized: "Turn Off") : String(localized: "Turn On"), systemImage: rule.enabled ? "pause.circle" : "play.circle", action: toggle)
        .tint(SemanticColor.accent.color)
    }
    .contextMenu {
      Button(String(localized: "Edit"), systemImage: "pencil", action: edit)
      Button(rule.enabled ? String(localized: "Turn Off") : String(localized: "Turn On"), systemImage: rule.enabled ? "pause.circle" : "play.circle", action: toggle)
      Divider()
      Button(String(localized: "Delete"), systemImage: "trash", role: .destructive, action: delete)
    }
  }
}

struct AirTrafficRuleEditor: View {
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State var draft: AirTrafficDraft
  let spaces: [SpaceEntry]
  let store: AirTrafficStore

  @Environment(\.dismiss) private var dismiss
  @FocusState private var textFocused: Bool

  var body: some View {
    let problem = draft.needsText ? nil : store.problem(with: draft.condition)
    NavigationStack {
      Form {
        Section {
          Picker(selection: $draft.kind) {
            ForEach(AirTrafficCondition.Kind.allCases) { Text($0.title).tag($0) }
          } label: {
            TileLabel(title: String(localized: "Condition"), systemImage: "link", tint: SettingsTint.blue)
          }
          if draft.kind.takesText {
            TextField(draft.kind.placeholder, text: $draft.text)
              .textInputAutocapitalization(.never)
              .autocorrectionDisabled()
              .keyboardType(draft.kind == .site ? .URL : .default)
              .submitLabel(.done)
              .focused($textFocused)
          }
          Toggle(isOn: $draft.enabled) {
            TileLabel(title: String(localized: "Enabled"), systemImage: "power", tint: SettingsTint.green)
          }
        } header: {
          Text("When a Link")
        } footer: {
          if let shown = draft.shownProblem(problem) {
            Text(shown)
              .textRole(.tiny)
              .foregroundStyle(ColorRoles.warningInk.style)
              .contentTransition(.opacity)
          }
        }
        Section {
          Picker(String(localized: "Open In"), selection: $draft.target) {
            ForEach(spaces) { space in
              TileLabel(title: space.name, systemImage: space.symbol ?? "square.stack.3d.up", tint: SettingsTint.deepBlue).tag(AirTrafficTarget.space(id: space.id))
            }
            if case .space(let id) = draft.target, !spaces.contains(where: { $0.id == id }) {
              TileLabel(title: String(localized: "Missing Space"), systemImage: "questionmark.square.dashed", tint: SettingsTint.neutral).tag(draft.target)
            }
            TileLabel(title: String(localized: "Incognito"), systemImage: "eyes", tint: SettingsTint.purple).tag(AirTrafficTarget.incognito)
          }
          .pickerStyle(.inline)
          .labelsHidden()
        } header: {
          Text("Open In")
        }
        if !draft.isNew {
          Section {
            SettingsActionRow(title: String(localized: "Delete Rule"), systemImage: "trash.fill", role: .destructive) {
              store.remove(ids: [draft.id])
              dismiss()
            }
          }
        }
      }
      .animation(reduceMotion ? nil : Motion.snap.animation, value: draft.kind)
      .navigationTitle(draft.isNew ? String(localized: "New Rule") : String(localized: "Edit Rule"))
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .cancellationAction) {
          Button(String(localized: "Cancel"), role: .cancel) { dismiss() }
        }
        ToolbarItem(placement: .confirmationAction) {
          Button(String(localized: "Save")) { save() }
            .fontWeight(.semibold)
            .disabled(!draft.canSave(problem: problem))
        }
      }
      .onAppear { textFocused = draft.isNew }
    }
    .presentationDetents([.large])
  }

  private func save() {
    if draft.isNew {
      store.add(draft.rule)
    } else {
      store.update(draft.rule)
    }
    dismiss()
  }
}
#endif
