#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

public struct SettingsRoot: View {
  let route: SheetRoute
  @Environment(AppModel.self) private var model
  @Environment(\.settingsServices) private var injected
  @State private var demo = DemoSettingsServices.forLaunch()
  @State private var path: [SettingsPage]

  public init(route: SheetRoute) {
    self.route = route
    _path = State(initialValue: SettingsDemo.argument("ArdiaSettingsPush").flatMap(SettingsPage.init(name:)).map { [$0] } ?? [])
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
      NavigationStack(path: $path) {
        Group {
          if let rootPage, rootPage.isOffered(services.offers) {
            SettingsPageView(page: rootPage, services: services, path: $path)
          } else {
            SettingsHome(services: services)
          }
        }
        .toolbar { doneButton }
        .navigationDestination(for: SettingsPage.self) { page in
          SettingsPageView(page: page, services: services, path: $path)
        }
      }
      .environment(\.settingsActions, SettingsActions(services: services, model: model))
    }
  }

  private var closeButton: some ToolbarContent {
    ToolbarItem(placement: .topBarTrailing) {
      Button(role: .close) { model.send(.dismissSheet) }
    }
  }

  private var doneButton: some ToolbarContent {
    ToolbarItem(placement: .confirmationAction) {
      Button(String(localized: "Done")) { model.send(.dismissSheet) }
        .fontWeight(.semibold)
        .tint(SemanticColor.accent.color)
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
    case .sync: SyncPage(services: services)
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
  @State private var query = ""
  @FocusState private var searchFocused: Bool

  var body: some View {
    let rows = SettingsRootRow.rows(matching: query, in: services)
    Form {
      ForEach(rows) { row in
        NavigationLink(value: row.page) {
          let label = TileLabel(title: row.title, systemImage: row.systemImage, tint: SettingsTiles.color(row.tint))
            .textRole(.body)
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
        .listRowInsets(EdgeInsets(top: Spacing.tight, leading: Spacing.page, bottom: Spacing.tight, trailing: Spacing.page))
        .listRowSeparator(.hidden)
      }
    }
    .listRowSpacing(0)
    .environment(\.defaultMinListRowHeight, HitTarget.control)
    .scrollDismissesKeyboard(.interactively)
    .overlay {
      if rows.isEmpty { ContentUnavailableView.search(text: query) }
    }
    .settingsChrome(String(localized: "Settings"))
    .safeAreaInset(edge: .bottom, spacing: 0) {
      searchField
        .padding(.horizontal, Spacing.page)
        .padding(.vertical, Spacing.hairline)
    }
  }

  private var searchField: some View {
    HStack(spacing: Spacing.tight) {
      Image(systemName: "magnifyingglass")
        .accessibilityHidden(true)
      TextField("Search Settings", text: $query)
        .foregroundStyle(SemanticColor.text.scheme.style)
        .tint(SemanticColor.accent.color)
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
        .accessibilityLabel("Clear Search")
      }
    }
    .textRole(.body)
    .foregroundStyle(SemanticColor.supporting.scheme.style)
    .padding(.leading, Spacing.page)
    .padding(.trailing, query.isEmpty ? Spacing.page : Spacing.hairline)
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
