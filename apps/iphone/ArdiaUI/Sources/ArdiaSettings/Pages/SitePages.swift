#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct SiteSettingsRootPage: View {
  let services: any SettingsServices
  @Environment(\.settingsActions) private var actions
  @Environment(\.pageMenuSource) private var pageMenu
  @State private var revoking: SitePermissionRow?
  @State private var heldBlockers: Bool?

  private var siteFacts: PageMenuFacts? {
    guard var facts = pageMenu?.facts, facts.isWebPage else { return nil }
    if let heldBlockers { facts.blockersOn = heldBlockers }
    return facts
  }

  var body: some View {
    Form {
      if let facts = siteFacts {
        thisSiteSection(facts)
      }
      Section(String(localized: "Content Blocking")) {
        Toggle(String(localized: "Block Ads"), isOn: services.binding(.blockingAds))
        Toggle(String(localized: "Block Trackers"), isOn: services.binding(.blockingTrackers))
        Toggle(String(localized: "Block Cookie Banners"), isOn: services.binding(.blockingCookieBanners))
        NavigationLink(value: SettingsPage.filterLists) {
          LabeledContent(SettingsPage.filterLists.title, value: services.filterLists.filter(\.isOn).count.formatted())
        }
        NavigationLink(value: SettingsPage.trustedSites) {
          LabeledContent(SettingsPage.trustedSites.title, value: SettingsCopy.trustedValue(services.trustedHosts))
        }
      }
      Section(String(localized: "Browsing")) {
        Picker(String(localized: "Night Shade"), selection: services.choiceBinding(.nightShade, as: NightShadeMode.self)) {
          ForEach(NightShadeMode.allCases) { Text($0.title).tag($0) }
        }
        .pickerStyle(.menu)
        .tint(.secondary)
        Picker(String(localized: "Swipe to Navigate"), selection: services.choiceBinding(.swipeNavigation, as: SwipeNavigation.self)) {
          ForEach(SwipeNavigation.allCases) { Text($0.title).tag($0) }
        }
        .pickerStyle(.menu)
        .tint(.secondary)
        Toggle(String(localized: "Collapse Bottom Bar"), isOn: services.binding(.collapseBottomBar))
      }
      if !services.sitePermissions.isEmpty {
        Section(String(localized: "Permissions")) {
          ForEach(services.sitePermissions) { row in
            Button { revoking = row } label: {
              HStack(spacing: Spacing.small) {
                Image(systemName: "globe")
                  .frame(width: 22, height: 22)
                  .foregroundStyle(.secondary)
                  .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                  Text(row.host).foregroundStyle(.primary)
                  Text(SettingsCopy.permissionSummary(row.kinds)).font(.footnote).foregroundStyle(.secondary)
                }
              }
            }
            .tint(.primary)
            .foregroundStyle(.primary)
            .swipeActions {
              Button(String(localized: "Revoke"), role: .destructive) { actions.run(.revoke(host: row.host, kind: nil)) }
            }
          }
        }
      }
    }
    .settingsChrome(SettingsPage.siteSettings.title)
    .onChange(of: pageMenu?.facts?.blockersOn) { _, _ in heldBlockers = nil }
    .onChange(of: services.trustedHosts) { _, _ in heldBlockers = nil }
    .confirmationDialog(revoking?.host ?? "", isPresented: Binding(get: { revoking != nil }, set: { if !$0 { revoking = nil } }), titleVisibility: .visible, presenting: revoking) { row in
      ForEach(row.kinds, id: \.self) { kind in
        Button(String(localized: "Revoke \(SettingsCopy.permissionSummary([kind]))"), role: .destructive) { actions.run(.revoke(host: row.host, kind: kind)) }
      }
      if row.kinds.count > 1 {
        Button(String(localized: "Revoke All"), role: .destructive) { actions.run(.revoke(host: row.host, kind: nil)) }
      }
    } message: { row in
      Text("Allowed: \(SettingsCopy.permissionSummary(row.kinds))")
    }
  }

  @ViewBuilder
  private func thisSiteSection(_ facts: PageMenuFacts) -> some View {
    let site = facts.site
    let steps = site.zoomSteps.sorted()
    let zoomOutTarget = steps.last { $0 < site.zoomPercent } ?? steps.first ?? site.zoomPercent
    let zoomInTarget = steps.first { $0 > site.zoomPercent } ?? steps.last ?? site.zoomPercent
    let canZoomOut = zoomOutTarget < site.zoomPercent
    let canZoomIn = zoomInTarget > site.zoomPercent
    Section(site.host) {
      Toggle(isOn: Binding(get: { facts.blockersOn }, set: { on in
        heldBlockers = on
        pageMenu?.perform(.setBlockers(on))
      })) {
        HStack(spacing: Spacing.small) {
          SettingsIconTile(systemImage: facts.blockersOn ? "hand.raised.fill" : "hand.raised.slash.fill", tint: SettingsTint.red)
          VStack(alignment: .leading, spacing: 2) {
            Text(String(localized: "Content Blockers"))
              .foregroundStyle(.primary)
            if facts.blockersOn, facts.blockedCount > 0 {
              Text("\(facts.blockedCount.formatted()) blocked")
                .font(.footnote)
                .monospacedDigit()
                .foregroundStyle(.secondary)
            }
          }
        }
      }
      .tint(ColorRoles.settingsSwitchTint)

      Toggle(isOn: Binding(get: { site.nightShade }, set: { pageMenu?.perform(.setNightShade($0)) })) {
        HStack(spacing: Spacing.small) {
          SettingsIconTile(systemImage: "moon.fill", tint: SettingsTint.indigo)
          Text(String(localized: "Night Shade"))
            .foregroundStyle(.primary)
        }
      }
      .tint(ColorRoles.settingsSwitchTint)

      HStack(spacing: Spacing.small) {
        SettingsIconTile(systemImage: "textformat.size", tint: SettingsTint.blue)
        Text(String(localized: "Page Zoom"))
          .foregroundStyle(.primary)
        Spacer(minLength: Spacing.tight)
        HStack(spacing: 0) {
          Button { pageMenu?.perform(.setZoom(percent: zoomOutTarget)) } label: {
            Image(systemName: "minus")
              .font(.subheadline.weight(.semibold))
              .foregroundStyle(canZoomOut ? AnyShapeStyle(.primary) : AnyShapeStyle(.tertiary))
              .frame(width: 34, height: 32)
              .contentShape(.rect)
          }
          .buttonStyle(.ardiaGlyphOnGlass)
          .disabled(!canZoomOut)
          .accessibilityLabel(Text("Zoom Out"))

          Button { pageMenu?.perform(.setZoom(percent: 100)) } label: {
            Text(site.zoomPercent.formatted(.percent.scale(1)))
              .font(.subheadline.weight(.medium))
              .monospacedDigit()
              .foregroundStyle(.primary)
              .frame(minWidth: 48, minHeight: 32)
              .contentShape(.rect)
          }
          .buttonStyle(.ardiaGlyphOnGlass)
          .accessibilityLabel(Text("Reset Zoom"))
          .accessibilityValue(Text(site.zoomPercent.formatted(.percent.scale(1))))

          Button { pageMenu?.perform(.setZoom(percent: zoomInTarget)) } label: {
            Image(systemName: "plus")
              .font(.subheadline.weight(.semibold))
              .foregroundStyle(canZoomIn ? AnyShapeStyle(.primary) : AnyShapeStyle(.tertiary))
              .frame(width: 34, height: 32)
              .contentShape(.rect)
          }
          .buttonStyle(.ardiaGlyphOnGlass)
          .disabled(!canZoomIn)
          .accessibilityLabel(Text("Zoom In"))
        }
        .background(Color(.tertiarySystemFill), in: Capsule())
      }

      Toggle(isOn: Binding(get: { site.desktopSite }, set: { pageMenu?.perform(.setDesktopSite($0)) })) {
        HStack(spacing: Spacing.small) {
          SettingsIconTile(systemImage: "desktopcomputer", tint: SettingsTint.neutral)
          Text(String(localized: "Desktop Site"))
            .foregroundStyle(.primary)
        }
      }
      .tint(ColorRoles.settingsSwitchTint)
    }
  }
}

struct FilterListsPage: View {
  let services: any SettingsServices
  @Environment(\.settingsActions) private var actions
  @State private var adding = false
  @State private var restoring = false

  private var groups: [String] {
    var seen: [String] = []
    for list in services.filterLists where !seen.contains(list.group) { seen.append(list.group) }
    return seen
  }

  var body: some View {
    Form {
      SettingsHeroView(title: SettingsPage.filterLists.title, subtitle: StatusLine(SettingsCopy.filterSummary(services.filterLists)), systemImage: "shield.lefthalf.filled", tint: SettingsTint.teal) { EmptyView() }
      Section {
        BusyButton(title: String(localized: "Update Now"), busyTitle: String(localized: "Updating Lists…"), isBusy: services.isBusy.contains(.updatingLists)) { actions.run(.updateLists) }
      } footer: {
        Text("Lists you add update when you tap Update Now.")
      }
      ForEach(groups, id: \.self) { group in
        Section(group) {
          ForEach(services.filterLists.filter { $0.group == group }) { list in
            NavigationLink(value: SettingsPage.filterList(list.id)) {
              Toggle(isOn: Binding(get: { list.isOn }, set: { actions.run(.setList(id: list.id, on: $0)) })) {
                DescriptionLabel(title: list.title, detail: facts(list))
              }
            }
          }
        }
      }
      Section {
        Button(String(localized: "Add a List…")) { adding = true }
        NavigationLink(value: SettingsPage.myFilters) {
          LabeledContent(String(localized: "My Filters"), value: SettingsCopy.myFiltersValue(services.myFilters))
        }
        Button(String(localized: "Restore Defaults…"), role: .destructive) { restoring = true }
      }
    }
    .settingsChrome(SettingsPage.filterLists.title, hero: true)
    .refreshable { _ = await actions.runAndWait(.updateLists) }
    .confirmationDialog(String(localized: "Restore Default Filter Lists?"), isPresented: $restoring, titleVisibility: .visible) {
      Button(String(localized: "Restore Defaults"), role: .destructive) { actions.run(.restoreDefaultLists) }
    } message: {
      Text(SettingsCopy.restoreListsMessage(customCount: services.filterLists.filter(\.isCustom).count))
    }
    .sheet(isPresented: $adding) { AddListSheet(services: services) }
  }

  private func facts(_ list: FilterListRow) -> String {
    switch list.status {
    case .updating: String(localized: "Updating…")
    case .failed(let reason): reason
    case .ready: list.rules == 1 ? String(localized: "1 rule") : String(localized: "\(list.rules.formatted()) rules")
    }
  }
}

struct AddListSheet: View {
  let services: any SettingsServices
  @Environment(\.dismiss) private var dismiss
  @Environment(\.settingsActions) private var actions
  @Environment(\.haptics) private var haptics
  @State private var address = ""
  @State private var failure: String?
  @State private var isAdding = false
  @FocusState private var focused: Bool

  private var problem: String? { SettingsCopy.addListProblem(address) }
  private var canAdd: Bool { !address.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && problem == nil && !isAdding }

  var body: some View {
    NavigationStack {
      Form {
        Section {
          TextField(String(localized: "List Address"), text: $address, prompt: Text(verbatim: "https://example.com/filters.txt"))
            .keyboardType(.URL)
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .submitLabel(.done)
            .focused($focused)
            .disabled(isAdding)
            .onSubmit(add)
            .onChange(of: address) { failure = nil }
        } footer: {
          footer
        }
      }
      .navigationTitle(String(localized: "Add a List"))
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .cancellationAction) {
          Button(String(localized: "Cancel")) { dismiss() }
            .disabled(isAdding)
        }
        ToolbarItem(placement: .confirmationAction) {
          if isAdding {
            ProgressView()
              .accessibilityLabel(String(localized: "Adding List"))
          } else {
            Button(String(localized: "Add"), action: add)
              .disabled(!canAdd)
          }
        }
      }
    }
    .presentationDetents([.medium, .large])
    .interactiveDismissDisabled(isAdding)
    .onAppear { focused = true }
  }

  @ViewBuilder
  private var footer: some View {
    if let failure {
      Text(failure).foregroundStyle(.red)
    } else if let problem {
      Text(problem)
    } else {
      Text("Adblock Plus or uBlock Origin format.")
    }
  }

  private func add() {
    guard canAdd else { return }
    isAdding = true
    let trimmed = address.trimmingCharacters(in: .whitespacesAndNewlines)
    Task {
      let added = await actions.runAndWait(.addList(url: trimmed))
      isAdding = false
      if added {
        _ = haptics?.play(.success)
        dismiss()
      } else {
        _ = haptics?.play(.error)
        failure = services.listRefusal ?? FilterListRefusal.couldNotSave.message
      }
    }
  }
}

struct FilterListPage: View {
  let services: any SettingsServices
  let id: String
  @Environment(\.settingsActions) private var actions
  @State private var removing = false

  var body: some View {
    Group {
      if let list = services.filterLists.first(where: { $0.id == id }) {
        Form {
          Section {
            Toggle(String(localized: "Use This List"), isOn: Binding(get: { list.isOn }, set: { actions.run(.setList(id: list.id, on: $0)) }))
          } footer: {
            if list.isDefault { Text("On by default in uBlock Origin.") }
          }
          if case .failed(let reason) = list.status {
            Section {
              Label(reason, systemImage: "exclamationmark.triangle.fill")
              Button(String(localized: "Try Again")) { actions.run(.updateLists) }
            }
          }
          Section {
            LabeledContent(String(localized: "Last Updated"), value: list.lastUpdated ?? String(localized: "Never"))
            LabeledContent(String(localized: "Rules"), value: list.rules.formatted())
            if list.skipped > 0 { LabeledContent(String(localized: "Skipped"), value: list.skipped.formatted()) }
          } footer: {
            if list.skipped > 0 { Text("Some rules need features Safari can’t run.") }
          }
          Section(String(localized: "Source")) {
            Text(list.source).font(.footnote).foregroundStyle(.secondary).textSelection(.enabled)
          }
          if list.isCustom {
            Section {
              Button(String(localized: "Remove List…"), role: .destructive) { removing = true }
            }
          }
        }
        .settingsChrome(list.title)
        .confirmationDialog(String(localized: "Remove This List?"), isPresented: $removing, titleVisibility: .visible) {
          Button(String(localized: "Remove List"), role: .destructive) { actions.run(.removeList(id: list.id)) }
        }
      } else {
        ContentUnavailableView(String(localized: "List Removed"), systemImage: "list.bullet")
      }
    }
  }
}

struct TrustedSitesPage: View {
  let services: any SettingsServices
  @Environment(\.settingsActions) private var actions

  var body: some View {
    Group {
      if services.trustedHosts.isEmpty {
        ContentUnavailableView(String(localized: "No Trusted Sites"), systemImage: "checkmark.shield", description: Text("Turn off content blockers for a site from its page menu."))
          .background(Color(.systemGroupedBackground))
      } else {
        Form {
          Section {
            ForEach(services.trustedHosts, id: \.self) { Text($0) }
              .onDelete { offsets in
                for index in offsets { actions.run(.untrust(host: services.trustedHosts[index])) }
              }
          }
        }
        .toolbar { EditButton() }
      }
    }
    .settingsChrome(SettingsPage.trustedSites.title)
  }
}

struct MyFiltersPage: View {
  let services: any SettingsServices
  @Environment(\.settingsActions) private var actions
  @State private var draft: String?

  var body: some View {
    let changed = draft != nil && draft != services.myFilters
    Form {
      Section {
        TextEditor(text: Binding(get: { draft ?? services.myFilters }, set: { draft = $0 }))
          .font(.system(.body, design: .monospaced))
          .frame(minHeight: 240)
          .textInputAutocapitalization(.never)
          .autocorrectionDisabled()
          .overlay(alignment: .topLeading) {
            if (draft ?? services.myFilters).isEmpty {
              Text(verbatim: "||ads.example.com^\nexample.com##.newsletter-popup")
                .font(.system(.body, design: .monospaced))
                .foregroundStyle(.tertiary)
                .padding(.top, 8)
                .padding(.leading, 5)
                .allowsHitTesting(false)
            }
          }
      }
      Section {
        Link(String(localized: "Filter Syntax"), destination: URL(string: "https://github.com/gorhill/uBlock/wiki/Static-filter-syntax")!)
      }
    }
    .settingsChrome(SettingsPage.myFilters.title)
    .navigationBarBackButtonHidden(changed)
    .toolbar {
      if changed {
        ToolbarItem(placement: .cancellationAction) { Button(String(localized: "Revert")) { draft = nil } }
        ToolbarItem(placement: .confirmationAction) {
          Button(String(localized: "Apply")) {
            actions.run(.setMyFilters(draft ?? ""))
            draft = nil
          }
          .buttonStyle(.glassProminent)
        }
      }
    }
  }
}

struct ClearDataPage: View {
  let services: any SettingsServices
  @Binding var path: [SettingsPage]
  @Environment(\.settingsActions) private var actions
  @Environment(\.haptics) private var haptics
  @State private var range = ClearRange.today
  @State private var choice = ClearChoice()
  @State private var confirming = false

  var body: some View {
    let effective = choice.effective(for: range)
    Form {
      Section {
        Picker(String(localized: "Time Range"), selection: $range) {
          ForEach(ClearRange.allCases) { Text($0.title).tag($0) }
        }
        .pickerStyle(.menu)
        .tint(.secondary)
      }
      Section {
        Toggle(String(localized: "History"), isOn: $choice.history)
        Toggle(String(localized: "Cache"), isOn: $choice.cache)
        Toggle(String(localized: "Cookies and Site Data"), isOn: $choice.cookies)
        if range == .allTime { Toggle(String(localized: "Archived Tabs"), isOn: $choice.archive) }
      } header: {
        Text("Clear")
      } footer: {
        Text(ClearDataCopy.footer(choice, range: range, syncs: services.sync.isEnabled))
          .contentTransition(.opacity)
          .animation(Motion.fade, value: choice)
      }
      Section {
        BusyButton(title: String(localized: "Clear Data…"), busyTitle: nil, isBusy: services.isBusy.contains(.clearing), role: .destructive) { confirming = true }
          .disabled(effective.isEmpty)
      }
    }
    .settingsChrome(SettingsPage.clearData.title)
    .confirmationDialog(ClearDataCopy.title(choice, range: range), isPresented: $confirming, titleVisibility: .visible) {
      Button(String(localized: "Clear Data"), role: .destructive) {
        Task {
          if await actions.runAndWait(.clearData(effective, range)) {
            _ = haptics?.play(.success)
            if !path.isEmpty { path.removeLast() }
          }
        }
      }
    } message: {
      Text(ClearDataCopy.message(effective))
    }
  }
}
#endif
