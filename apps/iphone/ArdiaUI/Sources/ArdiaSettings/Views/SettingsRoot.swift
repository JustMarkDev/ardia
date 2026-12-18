#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

public struct SettingsRoot: View {
  let route: SheetRoute
  @Environment(AppModel.self) private var model
  @Environment(\.settingsServices) private var injected
  @State private var demo = DemoSettingsServices.forLaunch()

  public init(route: SheetRoute) {
    self.route = route
  }

  private var services: any SettingsServices { injected ?? demo }

  private var rootPage: SettingsPage? {
    if case .settings(let name) = route, let name { return SettingsPage(name: name) }
    return nil
  }

  public var body: some View {
    switch route {
    case .passwordsPicker:
      NavigationStack {
        let detail = SettingsCopy.passwordsReady(services.passwords)
        ContentUnavailableView(String(localized: "No Passwords for This Site"), systemImage: "key", description: detail.isEmpty ? nil : Text(detail))
          .toolbar { closeButton }
          .navigationTitle(String(localized: "Passwords"))
          .navigationBarTitleDisplayMode(.inline)
      }
      .presentationDetents([.medium])
    default:
      SettingsStack(services: services, page: rootPage)
        .environment(\.settingsActions, SettingsActions(services: services, model: model))
    }
  }

  private var closeButton: some ToolbarContent {
    ToolbarItem(placement: .topBarTrailing) {
      Button(role: .close) { model.send(.dismissSheet) }
    }
  }
}

private struct SettingsStack: View {
  let services: any SettingsServices
  @Environment(AppModel.self) private var model
  @State private var path: [SettingsPage]

  init(services: any SettingsServices, page: SettingsPage?) {
    self.services = services
    let destination = SettingsDemo.argument("ArdiaSettingsPush").flatMap(SettingsPage.init(name:)) ?? page
    if let destination, destination.isOffered(services.offers) {
      _path = State(initialValue: destination.parents + [destination])
    } else {
      _path = State(initialValue: [])
    }
  }

  var body: some View {
    NavigationStack(path: $path) {
      SettingsHome(services: services)
        .toolbar { doneButton }
        .navigationDestination(for: SettingsPage.self) { destination in
          SettingsPageView(page: destination, services: services, path: $path)
        }
    }
  }

  private var doneButton: some ToolbarContent {
    ToolbarItem(placement: .confirmationAction) {
      Button(String(localized: "Done")) { model.send(.dismissSheet) }
        .fontWeight(.semibold)
    }
    .sharedBackgroundVisibility(.hidden)
  }
}

struct SettingsActions {
  let services: (any SettingsServices)?
  let model: AppModel?

  func run(_ command: SettingsCommand) {
    guard let services else { return }
    if command == .setUpAgain {
      model?.send(.dismissSheet)
      model?.send(.beginOnboarding)
    }
    if case .openInNewTab = command { model?.send(.dismissSheet) }
    Task { _ = await services.run(command) }
  }

  func open(_ route: SheetRoute) {
    model?.send(.present(route))
  }

  func runAndWait(_ command: SettingsCommand) async -> Bool {
    guard let services else { return false }
    return await services.run(command)
  }
}

extension EnvironmentValues {
  @Entry var settingsActions = SettingsActions(services: nil, model: nil)
}

struct SettingsPageView: View {
  @Environment(AppModel.self) private var model
  let page: SettingsPage
  let services: any SettingsServices
  @Binding var path: [SettingsPage]

  var body: some View {
    switch page {
    case .general: GeneralPage(services: services)
    case .privacy: PrivacyPage(services: services)
    case .tabs: TabsPage(services: services)
    case .pictureInPicture: PictureInPicturePage(services: services)
    case .search: SearchPage(services: services)
    case .searchEngine: SearchEnginePage(services: services)
    case .siteSearches: CustomSiteSearchesPage(core: model.core)
    case .experimental: ExperimentalPage(services: services)
    case .appearance: AppearancePage(services: services)
    case .appIcon: AppIconPage(services: services)
    case .theme: ThemePage(services: services)
    case .siteSettings: SiteSettingsRootPage(services: services)
    case .filterLists: FilterListsPage(services: services)
    case .filterList(let id): FilterListPage(services: services, id: id)
    case .trustedSites: TrustedSitesPage(services: services)
    case .myFilters: MyFiltersPage(services: services)
    case .clearData: ClearDataPage(services: services, path: $path)
    case .sync: SyncPage(services: services, path: $path)
    case .syncConnect: SyncConnectPage(services: services, path: $path)
    case .syncWords: PhrasePage(services: services, path: $path)
    case .defaultBrowser: DefaultBrowserPage(services: services)
    case .passwords: PasswordsPage(services: services)
    case .about: AboutPage(services: services)
    case .licenses: LicensesPage()
    case .whatsSent: WhatsSentPage(syncs: services.offers.sync)
    case .notifications: NotificationsPage(services: services)
    case .airTraffic: AirTrafficPage()
    }
  }
}

struct SettingsHome: View {
  let services: any SettingsServices
  @Environment(\.glassClarity) private var clarity
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var query = ""
  @FocusState private var searchFocused: Bool
  var metrics = SettingsTileMetrics()

  var body: some View {
    let rows = SettingsRootRow.rows(matching: query, in: services)
    let searching = !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    ScrollView {
      LazyVStack(spacing: 0) {
        ForEach(rows) { row in
          NavigationLink(value: row.page) {
            HStack(spacing: Spacing.tight) {
              rowLabel(row, searching: searching)
                .frame(maxWidth: .infinity, alignment: .leading)
              Image(systemName: "chevron.forward")
                .textRole(.caption)
                .fontWeight(.semibold)
                .foregroundStyle(SemanticColor.icon.scheme.style)
                .accessibilityHidden(true)
            }
            .multilineTextAlignment(.leading)
            .padding(.horizontal, Spacing.small)
            .padding(.vertical, Spacing.tight)
            .frame(minHeight: HitTarget.control)
          }
          .buttonStyle(.ardiaRow)
          .containerShape(.rect(cornerRadius: Radius.row, style: .continuous))
          .overlay(alignment: .top) {
            if row.id != rows.first?.id {
              Divider()
                .padding(.leading, metrics.titleInset)
                .padding(.horizontal, Spacing.small)
            }
          }
        }
      }
      .padding(.horizontal, Spacing.small)
    }
    .animation(reduceMotion ? nil : Motion.layout.animation, value: rows.map(\.id))
    .scrollDismissesKeyboard(.interactively)
    .overlay {
      if rows.isEmpty { ContentUnavailableView.search(text: query) }
    }
    .settingsChrome("")
    .toolbar {
      ToolbarItem(placement: .topBarLeading) {
        Text("Settings")
          .textRole(.title)
          .fontWeight(.bold)
          .foregroundStyle(SemanticColor.text.scheme.style)
          .fixedSize()
          .padding(.leading, Spacing.tight)
      }
      .sharedBackgroundVisibility(.hidden)
    }
    .safeAreaInset(edge: .bottom, spacing: 0) {
      searchField
        .padding(.horizontal, Spacing.page)
        .padding(.vertical, Spacing.hairline)
    }
  }

  @ViewBuilder private func rowLabel(_ row: SettingsRootRow, searching: Bool) -> some View {
    let label = TileLabel(
      title: row.title, systemImage: row.systemImage, tint: SettingsTiles.color(row.tint),
      detail: searching && !row.page.parents.isEmpty ? row.path : nil,
      appIcon: row.page == .appIcon ? services.appIcon : nil
    )
    .foregroundStyle(SemanticColor.text.scheme.style)
    if row.page == .sync {
      LabeledContent {
        syncStatus
          .textRole(.supporting)
          .contentTransition(.opacity)
      } label: {
        label
      }
    } else {
      label
    }
  }

  private var searchField: some View {
    HStack(spacing: Spacing.tight) {
      Image(systemName: "magnifyingglass")
        .accessibilityHidden(true)
      TextField("Search Settings", text: $query)
        .foregroundStyle(SemanticColor.text.scheme.style)
        .textInputAutocapitalization(.never)
        .autocorrectionDisabled()
        .submitLabel(.search)
        .focused($searchFocused)
        .onSubmit { searchFocused = false }
        .frame(minHeight: HitTarget.minimum)
      if !query.isEmpty {
        Button {
          query = ""
        } label: {
          Image(systemName: "xmark.circle.fill")
            .frame(width: HitTarget.minimum, height: HitTarget.minimum)
            .contentShape(.rect)
        }
        .buttonStyle(.ardiaGlyphOnGlass)
        .transition(reduceMotion ? .opacity : .scale(scale: 0.8).combined(with: .opacity))
        .accessibilityLabel("Clear Search")
      }
    }
    .textRole(.body)
    .foregroundStyle(SemanticColor.supporting.scheme.style)
    .padding(.leading, Spacing.page)
    .padding(.trailing, query.isEmpty ? Spacing.page : Spacing.hairline)
    .animation(reduceMotion ? Motion.fade : Motion.snap.animation, value: query.isEmpty)
    .clarityGlass(clarity.glass.interactive(), clarity: clarity, in: .capsule)
  }

  @ViewBuilder private var syncStatus: some View {
    let sync = services.sync
    if SettingsCopy.syncRow(sync).isWarning {
      Text("Needs Attention").foregroundStyle(ColorRoles.warningInk.style)
    } else {
      Text(sync.isEnabled ? String(localized: "On") : String(localized: "Off"))
        .foregroundStyle(SemanticColor.supporting.scheme.style)
    }
  }
}
#endif
