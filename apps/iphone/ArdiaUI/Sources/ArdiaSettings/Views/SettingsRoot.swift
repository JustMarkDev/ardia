#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

public struct SettingsRoot: View {
  let route: SheetRoute
  @Environment(AppModel.self) private var model
  @Environment(\.settingsServices) private var injected
  @State private var demo: DemoSettingsServices
  @State private var path: [SettingsPage]

  public init(route: SheetRoute) {
    self.route = route
    let name = SettingsDemo.argument("ArdiaSettingsDemo") ?? "default"
    _demo = State(initialValue: DemoSettingsServices.named(name))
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
        .tint(ColorRoles.formAccent.color)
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

  var body: some View {
    Form {
      if services.offers.sync {
        Section {
          NavigationLink(value: SettingsPage.sync) {
            SyncCard(line: SettingsCopy.syncRow(services.sync))
          }
        }
        .listSectionSpacing(SettingsHome.sectionSpacing)
      }
      ForEach(SettingsRootRow.groups(services.offers), id: \.self) { group in
        Section {
          ForEach(group) { row in link(row) }
        }
        .listSectionSpacing(SettingsHome.sectionSpacing)
      }
    }
    .settingsChrome(String(localized: "Settings"))
  }

  static let sectionSpacing: CGFloat = Spacing.small
  static let rowExtraHeight: CGFloat = Spacing.hairline

  private func link(_ row: SettingsRootRow) -> some View {
    NavigationLink(value: row.page) {
      TileLabel(title: row.page.title, systemImage: row.systemImage, tint: SettingsTiles.color(row.tint))
        .padding(.vertical, SettingsHome.rowExtraHeight / 2)
    }
  }
}

struct SyncCard: View {
  let line: StatusLine

  @Environment(\.dynamicTypeSize) private var typeSize

  var body: some View {
    let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: Spacing.tight)) : AnyLayout(HStackLayout(spacing: 14))
    layout {
      SettingsIconTile(systemImage: "macbook.and.iphone", tint: SettingsTint.blue, baseSide: 56)
      VStack(alignment: .leading, spacing: 2) {
        Text("Sync With Mac").font(.headline)
        Text(line.text)
          .font(.subheadline)
          .foregroundStyle(line.isWarning ? AnyShapeStyle(ColorRoles.warningInk.style) : AnyShapeStyle(.secondary))
          .contentTransition(.opacity)
      }
    }
    .padding(.vertical, 6)
    .accessibilityElement(children: .combine)
  }
}
#endif
