#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

struct SiteSettingsRootPage: View {
  let services: any SettingsServices
  @Environment(\.pageMenuSource) private var pageMenu
  @State private var query = ""
  @State private var selection: SiteSettingsTarget?

  var body: some View {
    let targets = services.siteTargets(current: pageMenu?.facts?.currentSite, matching: query)
    Form {
      ForEach(targets) { target in
        Button { selection = target } label: {
          HStack {
            TileLabel(
              title: target.id, systemImage: "globe", tint: SettingsTint.teal,
              detail: target.isCurrent ? String(localized: "Current Website") : nil)
            Spacer()
            Image(systemName: "chevron.forward")
              .textRole(.caption)
              .fontWeight(.semibold)
              .foregroundStyle(SemanticColor.icon.scheme.style)
              .accessibilityHidden(true)
          }
          .foregroundStyle(SemanticColor.text.scheme.style)
          .contentShape(.rect)
        }
        .buttonStyle(.ardiaRow)
        .swipeActions(edge: .trailing, allowsFullSwipe: true) {
          switch target {
          case .saved(let host):
            Button(role: .destructive) {
              Task {
                if await services.deleteSavedSite(host), selection == target { selection = nil }
              }
            } label: {
              Label(String(localized: "Delete"), systemImage: "trash")
            }
          case .current(let site) where services.hasSavedSite(site.host):
            Button(role: .destructive) {
              Task { _ = await services.deleteSavedSite(site.host) }
            } label: {
              Label(String(localized: "Delete"), systemImage: "trash")
            }
          case .current:
            EmptyView()
          }
        }
      }
    }
    .overlay {
      if targets.isEmpty {
        if query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
          ContentUnavailableView("No Websites", systemImage: "globe", description: Text("Websites with saved settings or permissions appear here."))
        } else {
          ContentUnavailableView.search(text: query)
        }
      }
    }
    .settingsChrome(SettingsPage.siteSettings.title)
    .searchable(text: $query, prompt: Text("Search Websites"))
    .textInputAutocapitalization(.never)
    .autocorrectionDisabled()
    .navigationDestination(item: $selection) { target in
      switch target {
      case .current(let site):
        SiteSettingsDetail.current(services, pageMenu, site)
      case .saved(let host):
        SiteSettingsDetail.saved(services, host)
      }
    }
  }
}

public struct CurrentSiteSettings: View {
  let source: any PageMenuSource
  let site: PageMenuSite
  @Environment(AppModel.self) private var model
  @Environment(\.dismiss) private var dismiss
  @State private var confirmingTranslate = false

  public init(source: any PageMenuSource, site: PageMenuSite) {
    self.source = source
    self.site = site
  }

  public var body: some View {
    Group {
      if let facts = source.facts, facts.currentSite == site {
        ScrollView {
          VStack(spacing: Spacing.small) {
            SiteSheetHeader(host: facts.site.host) { dismiss() }
            SiteSheetControls(
              facts: facts,
              perform: { source.perform($0, for: site) },
              showHidden: {
                source.perform(.showHiddenItems, for: site)
                model.send(.dismissSheet)
              },
              translate: {
                if facts.translateAsks {
                  confirmingTranslate = true
                } else {
                  runTranslate()
                }
              }
            )
            if !site.isPrivate {
              SiteSheetPermissions(permissions: facts.site.permissions) {
                source.perform($0, for: site)
              }
            }
          }
          .padding(Spacing.small)
        }
        .scrollBounceBehavior(.basedOnSize)
        .ignoresSafeArea(edges: .bottom)
      } else {
        ContentUnavailableView(String(localized: "Page Changed"), systemImage: "globe")
      }
    }
    .background { Color(.systemGroupedBackground).ignoresSafeArea() }
    .presentationDetents([.large])
    .presentationDragIndicator(.hidden)
    .confirmationDialog(String(localized: "Translate with Google?"), isPresented: $confirmingTranslate, titleVisibility: .visible) {
      Button(String(localized: "Translate")) { runTranslate() }
    } message: {
      Text("Google will see this page’s address.")
    }
  }

  private func runTranslate() {
    source.perform(.translate, for: site)
    model.send(.dismissSheet)
  }
}

private struct SiteSheetHeader: View {
  let host: String
  let close: () -> Void

  private var topCorner: CGFloat {
    Radius.concentric(outer: Radius.sheet, inset: Spacing.small)
  }

  var body: some View {
    HStack(spacing: 0) {
      Image(systemName: "globe")
        .font(.system(size: TextRole.body.referenceSize))
        .foregroundStyle(SemanticColor.supporting.scheme.style)
        .frame(width: HitTarget.minimum, height: 46)
        .accessibilityHidden(true)
      Text(host)
        .textRole(.supporting)
        .fontWeight(.medium)
        .foregroundStyle(SemanticColor.supporting.scheme.style)
        .lineLimit(1)
        .truncationMode(.middle)
        .frame(maxWidth: .infinity)
        .padding(.horizontal, Spacing.hairline)
        .accessibilityAddTraits(.isHeader)
      Button(action: close) {
        Image(systemName: "xmark")
          .font(.system(size: TextRole.body.referenceSize))
          .foregroundStyle(SemanticColor.text.scheme.style)
          .frame(width: HitTarget.minimum, height: 46)
          .contentShape(.rect)
      }
      .buttonStyle(.ardiaGlyphOnGlass)
      .accessibilityLabel(Text("Close"))
    }
    .padding(.horizontal, Spacing.hairline)
    .frame(minHeight: 46)
    .background(
      Color(.secondarySystemGroupedBackground),
      in: UnevenRoundedRectangle(
        topLeadingRadius: topCorner,
        bottomLeadingRadius: Radius.card,
        bottomTrailingRadius: Radius.card,
        topTrailingRadius: topCorner,
        style: .continuous
      )
    )
  }
}

private struct SiteSheetCard<Content: View>: View {
  let isLast: Bool
  @ViewBuilder var content: Content

  var body: some View {
    VStack(spacing: 0) {
      content
    }
    .background(Color(.secondarySystemGroupedBackground))
    .clipShape(
      ConcentricRectangle(
        uniformTopCorners: .fixed(Radius.card),
        uniformBottomCorners: isLast ? .concentric(minimum: .fixed(Radius.card)) : .fixed(Radius.card)
      )
    )
  }
}

private enum SiteSheetMetrics {
  static let iconColumn: CGFloat = 30
  static let iconGap: CGFloat = 14
}

private struct SiteSheetRow<Trailing: View>: View {
  let title: String
  let systemImage: String
  var foreground: SemanticColor = .text
  var iconForeground: SemanticColor?
  @ViewBuilder var trailing: Trailing
  @ScaledMetric(relativeTo: TextRole.body.style) private var iconColumn: CGFloat = SiteSheetMetrics.iconColumn

  var body: some View {
    HStack(spacing: SiteSheetMetrics.iconGap) {
      Image(systemName: systemImage)
        .textRole(.title)
        .fontWeight(.regular)
        .foregroundStyle((iconForeground ?? foreground).scheme.style)
        .frame(width: iconColumn)
        .accessibilityHidden(true)
      Text(title)
        .textRole(.body)
        .foregroundStyle(foreground.scheme.style)
        .padding(.vertical, Spacing.tight)
      Spacer(minLength: Spacing.tight)
      trailing
    }
    .padding(.horizontal, Spacing.page)
    .frame(minHeight: 52)
    .contentShape(.rect)
  }
}

private struct SiteSheetDivider: View {
  @ScaledMetric(relativeTo: TextRole.body.style) private var iconColumn: CGFloat = SiteSheetMetrics.iconColumn

  var body: some View {
    Divider().padding(.leading, Spacing.page + iconColumn + SiteSheetMetrics.iconGap)
  }
}

private struct SiteSheetControls: View {
  let facts: PageMenuFacts
  let perform: (PageMenuAction) -> Void
  let showHidden: () -> Void
  let translate: () -> Void

  private var translateTitle: String {
    facts.translateLanguage.map { String(localized: "Translate to \($0)") } ?? String(localized: "Translate")
  }

  var body: some View {
    let site = facts.site
    let steps = site.zoomSteps.sorted()
    let zoomOutTarget = steps.last { $0 < site.zoomPercent } ?? steps.first ?? site.zoomPercent
    let zoomInTarget = steps.first { $0 > site.zoomPercent } ?? steps.last ?? site.zoomPercent
    let canZoomOut = zoomOutTarget < site.zoomPercent
    let canZoomIn = zoomInTarget > site.zoomPercent
    let showBlockers = !facts.isPrivate && site.offersBlockers
    let showNightShade = site.offersNightShade

    SiteSheetCard(isLast: facts.isPrivate) {
      if showBlockers {
        SiteSheetRow(
          title: String(localized: "Content Blockers"),
          systemImage: facts.blockersOn ? "hand.raised" : "hand.raised.slash"
        ) {
          HStack(spacing: Spacing.tight) {
            if facts.blockersOn, facts.blockedCount > 0 {
              Text(facts.blockedCount.formatted())
                .textRole(.supporting)
                .monospacedDigit()
                .foregroundStyle(SemanticColor.supporting.scheme.style)
            }
            Toggle(String(localized: "Content Blockers"), isOn: Binding(get: { facts.blockersOn }, set: { perform(.setBlockers($0)) }))
              .labelsHidden()
              .tint(ColorRoles.settingsSwitchTint)
          }
        }
        SiteSheetDivider()
      }

      if showNightShade {
        SiteSheetRow(title: String(localized: "Night Shade"), systemImage: "moon") {
          Toggle(String(localized: "Night Shade"), isOn: Binding(get: { site.nightShade }, set: { perform(.setNightShade($0)) }))
            .labelsHidden()
            .tint(ColorRoles.settingsSwitchTint)
        }
        SiteSheetDivider()
      }

      SiteSheetRow(title: String(localized: "Page Zoom"), systemImage: "textformat.size") {
        HStack(spacing: 0) {
          Button { perform(.setZoom(percent: zoomOutTarget)) } label: {
            Image(systemName: "minus")
              .textRole(.supporting)
              .fontWeight(.semibold)
              .foregroundStyle((canZoomOut ? SemanticColor.text : .icon).scheme.style)
              .frame(width: HitTarget.minimum, height: HitTarget.minimum)
              .contentShape(.rect)
          }
          .buttonStyle(.ardiaGlyphOnGlass)
          .disabled(!canZoomOut)
          .accessibilityLabel(Text("Zoom Out"))

          Button { perform(.setZoom(percent: 100)) } label: {
            Text(site.zoomPercent.formatted(.percent.scale(1)))
              .textRole(.supporting)
              .fontWeight(.medium)
              .monospacedDigit()
              .foregroundStyle(SemanticColor.text.scheme.style)
              .frame(minWidth: HitTarget.control, minHeight: HitTarget.minimum)
              .contentShape(.rect)
          }
          .buttonStyle(.ardiaGlyphOnGlass)
          .accessibilityLabel(Text("Reset Zoom"))
          .accessibilityValue(Text(site.zoomPercent.formatted(.percent.scale(1))))

          Button { perform(.setZoom(percent: zoomInTarget)) } label: {
            Image(systemName: "plus")
              .textRole(.supporting)
              .fontWeight(.semibold)
              .foregroundStyle((canZoomIn ? SemanticColor.text : .icon).scheme.style)
              .frame(width: HitTarget.minimum, height: HitTarget.minimum)
              .contentShape(.rect)
          }
          .buttonStyle(.ardiaGlyphOnGlass)
          .disabled(!canZoomIn)
          .accessibilityLabel(Text("Zoom In"))
        }
        .background(SemanticColor.rest.color, in: .capsule)
      }

      SiteSheetDivider()

      SiteSheetRow(title: String(localized: "Desktop Site"), systemImage: "desktopcomputer") {
        Toggle(String(localized: "Desktop Site"), isOn: Binding(get: { site.desktopSite }, set: { perform(.setDesktopSite($0)) }))
          .labelsHidden()
          .tint(ColorRoles.settingsSwitchTint)
      }

      if facts.hiddenItemCount > 0 {
        SiteSheetDivider()
        Button(action: showHidden) {
          SiteSheetRow(title: String(localized: "Show Hidden Items (\(facts.hiddenItemCount))"), systemImage: "eye") { EmptyView() }
        }
        .buttonStyle(.ardiaRow)
      }

      if facts.translateOffered {
        SiteSheetDivider()
        Button(action: translate) {
          SiteSheetRow(title: translateTitle, systemImage: "translate") { EmptyView() }
        }
        .buttonStyle(.ardiaRow)
      }
    }
  }
}

private struct SiteSheetPermissions: View {
  let permissions: [SitePermissionKind]
  let perform: (PageMenuAction) -> Void

  var body: some View {
    VStack(alignment: .leading, spacing: Spacing.tight) {
      Text("Permissions")
        .textRole(.caption)
        .foregroundStyle(SemanticColor.supporting.scheme.style)
        .padding(.horizontal, Spacing.page)
      SiteSheetCard(isLast: true) {
        if permissions.isEmpty {
          SiteSheetRow(
            title: String(localized: "No Permissions Granted"),
            systemImage: "lock.shield",
            foreground: .supporting,
            iconForeground: .icon
          ) { EmptyView() }
        } else {
          ForEach(Array(permissions.enumerated()), id: \.element) { index, kind in
            if index > 0 { SiteSheetDivider() }
            Button(role: .destructive) {
              perform(.revoke(kind))
            } label: {
              SiteSheetRow(
                title: String(localized: "Revoke \(SettingsCopy.permissionSummary([kind.rawValue]))"),
                systemImage: permissionImage(kind),
                foreground: .destructive
              ) { EmptyView() }
            }
            .buttonStyle(.ardiaRow)
          }
          if permissions.count > 1 {
            SiteSheetDivider()
            Button(role: .destructive) {
              for kind in permissions { perform(.revoke(kind)) }
            } label: {
              SiteSheetRow(
                title: String(localized: "Revoke All"),
                systemImage: "xmark.shield",
                foreground: .destructive
              ) { EmptyView() }
            }
            .buttonStyle(.ardiaRow)
          }
        }
      }
    }
  }

  private func permissionImage(_ kind: SitePermissionKind) -> String {
    switch kind {
    case .camera: "camera"
    case .microphone: "mic"
    case .location: "location"
    }
  }
}

private enum SiteSettingsDetail: View {
  case current(any SettingsServices, (any PageMenuSource)?, PageMenuSite)
  case saved(any SettingsServices, String)

  var body: some View {
    Form {
      switch self {
      case .current(let services, let source, let target):
        if let source, let facts = source.facts, facts.currentSite == target {
          SiteControls(site: facts.site, isPrivate: target.isPrivate, blockersOn: facts.blockersOn, blockedCount: facts.blockedCount) {
            source.perform($0, for: target)
          }
          if !target.isPrivate, services.hasSavedSite(target.host) {
            Section {
              SettingsActionRow(title: String(localized: "Delete Site Settings"), systemImage: "trash", role: .destructive) {
                Task { _ = await services.deleteSavedSite(target.host) }
              }
            }
          }
        } else {
          ContentUnavailableView(String(localized: "Page Changed"), systemImage: "globe")
        }
      case .saved(let services, let host):
        SavedSiteControls(services: services, host: host)
      }
    }
    .settingsChrome(SettingsPage.siteSettings.title)
  }
}

private struct SavedSiteControls: View {
  let services: any SettingsServices
  let host: String
  @Environment(\.colorScheme) private var colorScheme
  @Environment(\.dismiss) private var dismiss

  var body: some View {
    let blockers = SiteBlockers(host: host, trustedHosts: services.trustedHosts)
    SiteControls(
      site: services.savedSite(host, dark: colorScheme == .dark), isPrivate: false,
      blockersOn: blockers.enabled, inherited: blockers.inherited
    ) {
      services.performSavedSiteAction($0, host: host)
    }
    Section {
      SettingsActionRow(title: String(localized: "Delete Site Settings"), systemImage: "trash", role: .destructive) {
        Task {
          if await services.deleteSavedSite(host) { dismiss() }
        }
      }
    }
  }
}

private struct SiteControls: View {
  let site: SiteFacts
  let isPrivate: Bool
  let blockersOn: Bool
  var blockedCount = 0
  var inherited = false
  let perform: (PageMenuAction) -> Void

  var body: some View {
    let steps = site.zoomSteps.sorted()
    let zoomOutTarget = steps.last { $0 < site.zoomPercent } ?? steps.first ?? site.zoomPercent
    let zoomInTarget = steps.first { $0 > site.zoomPercent } ?? steps.last ?? site.zoomPercent
    let canZoomOut = zoomOutTarget < site.zoomPercent
    let canZoomIn = zoomInTarget > site.zoomPercent
    Section(site.host) {
      if !isPrivate, site.offersBlockers, !inherited {
        Toggle(isOn: Binding(get: { blockersOn }, set: { perform(.setBlockers($0)) })) {
          TileLabel(
            title: String(localized: "Content Blockers"),
            systemImage: blockersOn ? "hand.raised.fill" : "hand.raised.slash.fill", tint: SettingsTint.red,
            detail: blockersOn && blockedCount > 0 ? String(localized: "\(blockedCount.formatted()) blocked") : nil
          )
        }
        .tint(ColorRoles.settingsSwitchTint)
      }

      if site.offersNightShade {
        Toggle(isOn: Binding(get: { site.nightShade }, set: { perform(.setNightShade($0)) })) {
          TileLabel(title: String(localized: "Night Shade"), systemImage: "moon.fill", tint: SettingsTint.indigo)
        }
        .tint(ColorRoles.settingsSwitchTint)
      }

      LabeledContent {
        HStack(spacing: 0) {
          Button { perform(.setZoom(percent: zoomOutTarget)) } label: {
            Image(systemName: "minus")
              .textRole(.supporting)
              .fontWeight(.semibold)
              .foregroundStyle((canZoomOut ? SemanticColor.text : .icon).scheme.style)
              .frame(width: HitTarget.minimum, height: HitTarget.minimum)
              .contentShape(.rect)
          }
          .buttonStyle(.ardiaGlyphOnGlass)
          .disabled(!canZoomOut)
          .accessibilityLabel(Text("Zoom Out"))

          Button { perform(.setZoom(percent: 100)) } label: {
            Text(site.zoomPercent.formatted(.percent.scale(1)))
              .textRole(.supporting)
              .fontWeight(.medium)
              .monospacedDigit()
              .foregroundStyle(SemanticColor.text.scheme.style)
              .frame(minWidth: HitTarget.control, minHeight: HitTarget.minimum)
              .contentShape(.rect)
          }
          .buttonStyle(.ardiaGlyphOnGlass)
          .accessibilityLabel(Text("Reset Zoom"))
          .accessibilityValue(Text(site.zoomPercent.formatted(.percent.scale(1))))

          Button { perform(.setZoom(percent: zoomInTarget)) } label: {
            Image(systemName: "plus")
              .textRole(.supporting)
              .fontWeight(.semibold)
              .foregroundStyle((canZoomIn ? SemanticColor.text : .icon).scheme.style)
              .frame(width: HitTarget.minimum, height: HitTarget.minimum)
              .contentShape(.rect)
          }
          .buttonStyle(.ardiaGlyphOnGlass)
          .disabled(!canZoomIn)
          .accessibilityLabel(Text("Zoom In"))
        }
        .background(SemanticColor.rest.color, in: .capsule)
      } label: {
        TileLabel(title: String(localized: "Page Zoom"), systemImage: "textformat.size", tint: SettingsTint.blue)
      }

      Toggle(isOn: Binding(get: { site.desktopSite }, set: { perform(.setDesktopSite($0)) })) {
        TileLabel(title: String(localized: "Desktop Site"), systemImage: "desktopcomputer", tint: SettingsTint.neutral)
      }
      .tint(ColorRoles.settingsSwitchTint)
    }
    if !isPrivate {
      Section(String(localized: "Permissions")) {
        if site.permissions.isEmpty {
          Text("No permissions granted.")
            .foregroundStyle(SemanticColor.supporting.scheme.style)
        }
        ForEach(site.permissions, id: \.self) { kind in
          SettingsActionRow(title: String(localized: "Revoke \(SettingsCopy.permissionSummary([kind.rawValue]))"), role: .destructive) {
            perform(.revoke(kind))
          }
        }
        if site.permissions.count > 1 {
          SettingsActionRow(title: String(localized: "Revoke All"), role: .destructive) {
            for kind in site.permissions { perform(.revoke(kind)) }
          }
        }
      }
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
      SettingsHeroView(title: SettingsPage.filterLists.title, subtitle: StatusLine(SettingsCopy.filterSummary(services.filterLists)), systemImage: "shield.lefthalf.filled", tint: SettingsTint.teal) {
        Button { actions.run(.updateLists) } label: {
          Label(services.isBusy.contains(.updatingLists) ? String(localized: "Updating Lists…") : String(localized: "Update Now"), systemImage: "arrow.clockwise")
            .textRole(.label)
        }
        .buttonStyle(.ardia(.secondary))
        .loading(services.isBusy.contains(.updatingLists))
        .padding(.top, Spacing.tight)
      }
      ForEach(groups, id: \.self) { group in
        Section(group) {
          ForEach(services.filterLists.filter { $0.group == group }) { list in
            NavigationLink(value: SettingsPage.filterList(list.id)) {
              Toggle(isOn: Binding(get: { list.isOn }, set: { actions.run(.setList(id: list.id, on: $0)) })) {
                TileLabel(title: list.title, systemImage: "shield.lefthalf.filled", tint: SettingsTint.teal, detail: facts(list))
              }
            }
          }
        }
      }
      Section {
        SettingsPageLink(page: .myFilters, value: SettingsCopy.myFiltersValue(services.myFilters))
        SettingsActionRow(title: String(localized: "Restore Defaults…"), systemImage: "arrow.counterclockwise", role: .destructive) { restoring = true }
      }
    }
    .settingsChrome(SettingsPage.filterLists.title, hero: true)
    .toolbar {
      ToolbarItem(placement: .topBarTrailing) {
        Button(String(localized: "Add a List"), systemImage: "plus") { adding = true }
      }
    }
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
            .textRole(.tiny)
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
      Text(failure).foregroundStyle(SemanticColor.destructive.scheme.style)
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
            Toggle(isOn: Binding(get: { list.isOn }, set: { actions.run(.setList(id: list.id, on: $0)) })) {
              TileLabel(title: String(localized: "Use This List"), systemImage: "shield.lefthalf.filled", tint: SettingsTint.teal)
            }
          } footer: {
            if list.isDefault { Text("On by default in uBlock Origin.").textRole(.tiny) }
          }
          if case .failed(let reason) = list.status {
            Section {
              TileLabel(title: reason, systemImage: "exclamationmark.triangle.fill", tint: SettingsTint.orange)
              SettingsActionRow(title: String(localized: "Try Again"), systemImage: "arrow.clockwise") { actions.run(.updateLists) }
            }
          }
          Section {
            LabeledContent(String(localized: "Last Updated"), value: list.lastUpdated ?? String(localized: "Never"))
            LabeledContent(String(localized: "Rules"), value: list.rules.formatted())
            if list.skipped > 0 { LabeledContent(String(localized: "Skipped"), value: list.skipped.formatted()) }
            VStack(alignment: .leading, spacing: Spacing.hairline) {
              Text("Source")
              Text(list.source).textRole(.tiny).foregroundStyle(SemanticColor.supporting.scheme.style).textSelection(.enabled)
            }
          } footer: {
            if list.skipped > 0 { Text("Some rules need features Safari can’t run.").textRole(.tiny) }
          }
          if list.isCustom {
            Section {
              SettingsActionRow(title: String(localized: "Remove List…"), systemImage: "trash.fill", role: .destructive) { removing = true }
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
        ContentUnavailableView(String(localized: "No Trusted Sites"), systemImage: "checkmark.shield", description: Text("Turn off content blockers in a site’s page menu.").font(TextRole.tiny.font))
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
                .padding(.top, Spacing.tight)
                .padding(.leading, 5)
                .allowsHitTesting(false)
            }
          }
      }
      Section {
        Link(destination: URL(string: "https://github.com/gorhill/uBlock/wiki/Static-filter-syntax")!) {
          TileLabel(title: String(localized: "Filter Syntax"), systemImage: "doc.text.fill", tint: SettingsTint.blue)
        }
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
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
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
        Picker(selection: $range) {
          ForEach(ClearRange.allCases) { Text($0.title).tag($0) }
        } label: {
          TileLabel(title: String(localized: "Time Range"), systemImage: "calendar", tint: SettingsTint.red)
        }
        .pickerStyle(.menu)
        .tint(SemanticColor.supporting.color)
      }
      Section {
        Toggle(isOn: $choice.history) {
          TileLabel(title: String(localized: "History"), systemImage: "clock.fill", tint: SettingsTint.orange)
        }
        Toggle(isOn: $choice.cache) {
          TileLabel(title: String(localized: "Cache"), systemImage: "internaldrive.fill", tint: SettingsTint.neutral)
        }
        Toggle(isOn: $choice.cookies) {
          TileLabel(title: String(localized: "Cookies and Site Data"), systemImage: "globe", tint: SettingsTint.teal)
        }
        if range == .allTime {
          Toggle(isOn: $choice.archive) {
            TileLabel(title: String(localized: "Archived Tabs"), systemImage: "archivebox.fill", tint: SettingsTint.orange)
          }
        }
      } header: {
        Text("Clear")
      } footer: {
        Text(ClearDataCopy.footer(choice, range: range, syncs: services.sync.isEnabled))
          .textRole(.tiny)
          .contentTransition(.opacity)
          .animation(Motion.fade, value: choice)
      }
      Section {
        SettingsActionRow(title: String(localized: "Clear Data…"), systemImage: "trash.fill", isBusy: services.isBusy.contains(.clearing), role: .destructive) { confirming = true }
          .disabled(effective.isEmpty)
      }
    }
    .animation(reduceMotion ? nil : Motion.layout.animation, value: range)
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
