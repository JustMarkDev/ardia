#if os(iOS)
import ArdiaDesign
import ArdiaShell
import SwiftUI

extension SettingsStorage {
  func binding(_ key: SettingsKey) -> Binding<Bool> {
    Binding(get: { self.bool(key) }, set: { self.setBool(key, $0) })
  }

  func choiceBinding<Choice: SettingsChoice>(_ key: SettingsKey, as type: Choice.Type) -> Binding<Choice> {
    Binding(get: { self.choice(key, as: type) }, set: { self.setChoice(key, $0) })
  }
}

struct GeneralPage: View {
  let services: any SettingsServices
  @Environment(\.settingsActions) private var actions

  var body: some View {
    Form {
      Section {
        if SettingsPage.defaultBrowser.isOffered(services.offers) {
          SettingsPageLink(page: .defaultBrowser)
        }
        SettingPicker(.appLinks, selection: services.choiceBinding(.appLinks, as: AppLinks.self)) {
          ForEach(AppLinks.allCases) { Text($0.title).tag($0) }
        }
        SettingsPageLink(page: .airTraffic)
      } header: {
        Text("Links")
      } footer: {
        Text(SettingsCopy.linksFooter)
          .textRole(.tiny)
      }
      Section(String(localized: "Browsing")) {
        SettingPicker(.swipeNavigation, selection: services.choiceBinding(.swipeNavigation, as: SwipeNavigation.self)) {
          ForEach(SwipeNavigation.allCases) { Text($0.title).tag($0) }
        }
        SettingToggle(.collapseBottomBar, isOn: services.binding(.collapseBottomBar))
        SettingPicker(.nightShade, selection: services.choiceBinding(.nightShade, as: NightShadeMode.self)) {
          ForEach(NightShadeMode.allCases) { Text($0.title).tag($0) }
        }
        SettingsPageLink(page: .notifications)
        if SettingsItem.pinchToSummarize.isShown(in: services) {
          SettingToggle(.pinchToSummarize, isOn: services.binding(.pageSummaries))
        }
      }
      Section(String(localized: "About")) {
        SettingsActionRow(.setUpAgain) { actions.run(.setUpAgain) }
        SettingsPageLink(page: .about)
      }
    }
    .settingsChrome(SettingsPage.general.title)
  }
}

struct PrivacyPage: View {
  let services: any SettingsServices

  var body: some View {
    Form {
      Section(String(localized: "Content Blocking")) {
        SettingToggle(.blockAds, isOn: services.binding(.blockingAds))
        SettingToggle(.blockTrackers, isOn: services.binding(.blockingTrackers))
        SettingToggle(.blockCookieBanners, isOn: services.binding(.blockingCookieBanners))
        SettingsPageLink(page: .filterLists, value: services.filterLists.filter(\.isOn).count.formatted())
        SettingsPageLink(page: .trustedSites, value: SettingsCopy.trustedValue(services.trustedHosts))
      }
      Section {
        SettingsPageLink(page: .clearData)
        SettingToggle(.clearDataOnExit, isOn: services.binding(.clearDataOnExit))
      } header: {
        Text("Browsing Data")
      } footer: {
        Text(SettingsCopy.clearOnExitDetail)
          .textRole(.tiny)
      }
      Section(String(localized: "Usage Stats")) {
        SettingToggle(.anonymousStats, isOn: services.binding(.telemetrySharing))
        SettingsPageLink(page: .whatsSent)
      }
    }
    .settingsChrome(SettingsPage.privacy.title)
  }
}

struct TabsPage: View {
  let services: any SettingsServices
  @Environment(\.settingsActions) private var actions

  var body: some View {
    Form {
      Section {
        SettingPicker(.tabView, systemImage: services.bool(.deckGrid) ? "square.grid.2x2.fill" : nil, selection: Binding(
          get: { services.bool(.deckGrid) ? TabViewStyle.grid : .stack },
          set: { services.setBool(.deckGrid, $0 == .grid) }
        )) {
          ForEach(TabViewStyle.allCases) { Text($0.title).tag($0) }
        }
        SettingPicker(.archiveInactiveTabs, selection: services.choiceBinding(.autoArchiveInterval, as: TabArchiveInterval.self)) {
          ForEach(TabArchiveInterval.allCases) { Text($0.title).tag($0) }
        }
        Button {
          actions.open(.archive)
        } label: {
          HStack {
            TileLabel(.archivedTabs)
              .foregroundStyle(SemanticColor.text.scheme.style)
            Spacer()
            Image(systemName: "chevron.forward")
              .textRole(.caption)
              .fontWeight(.semibold)
              .foregroundStyle(SemanticColor.icon.scheme.style)
              .accessibilityHidden(true)
          }
          .contentShape(.rect)
        }
        .buttonStyle(.ardiaRow)
        .accessibilityHint(Text("Opens your archived tabs"))
        .setting(.archivedTabs)
      }
      Section {
        SettingsActionRow(.exportTabs) { actions.run(.exportTabs) }
      }
    }
    .settingsChrome(SettingsPage.tabs.title)
  }
}

struct PictureInPicturePage: View {
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  let services: any SettingsServices

  var body: some View {
    Form {
      Section {
        SettingToggle(.keepPlaying, isOn: services.binding(.keepsPlaying))
        SettingToggle(.miniPlayer, isOn: services.binding(.miniPlayer))
        if SettingsItem.popOutVideo.isShown(in: services) {
          SettingToggle(.popOutVideo, isOn: services.binding(.autoPictureInPicture))
        }
        if SettingsItem.miniPlayerEverySpace.isShown(in: services) {
          SettingToggle(.miniPlayerEverySpace, isOn: services.binding(.miniPlayerEverySpace))
        }
        SettingPicker(.skipLength, selection: Binding(
          get: { SkipLength(rawValue: Int(services.number(.mediaSkipSeconds))) ?? .fifteen },
          set: { services.set(.mediaSkipSeconds, to: .number(Double($0.rawValue))) }
        )) {
          ForEach(SkipLength.allCases) { Text($0.title).tag($0) }
        }
      }
    }
    .animation(reduceMotion ? nil : Motion.layout.animation, value: services.bool(.miniPlayer))
    .settingsChrome(SettingsPage.pictureInPicture.title)
  }
}

struct SearchPage: View {
  let services: any SettingsServices
  @Environment(AppModel.self) private var model
  @State private var siteSearchCount = 0

  var body: some View {
    Form {
      Section {
        SettingsPageLink(page: .searchEngine, value: services.syncedEngine ?? SettingsCopy.searchEngineName(services.text(.searchEngine) ?? "google", engines: services.engines))
        SettingToggle(.searchSuggestions, isOn: services.binding(.searchSuggestions))
        SettingsPageLink(page: .siteSearches, value: SiteSearchCopy.summary(siteSearchCount))
      } footer: {
        Text(SiteSearchCopy.footer)
          .textRole(.tiny)
      }
    }
    .onAppear(perform: countSiteSearches)
    .task {
      for await event in model.core.events() where SiteSearchList.reloads(on: event) { countSiteSearches() }
    }
    .settingsChrome(SettingsPage.search.title)
  }

  private func countSiteSearches() {
    siteSearchCount = model.core.omnibox?.siteSearches().count ?? 0
  }
}

struct SearchEnginePage: View {
  let services: any SettingsServices

  var body: some View {
    Form {
      if let synced = services.syncedEngine {
        Section {
          LabeledContent {
            Text(synced)
          } label: {
            TileLabel(title: String(localized: "From Your Mac"), systemImage: "macbook", tint: SettingsTint.blue)
          }
        }
      } else {
        Section {
          Picker(SettingsPage.searchEngine.title, selection: Binding(
            get: { services.text(.searchEngine) ?? "google" },
            set: { services.set(.searchEngine, to: .text($0)) }
          )) {
            ForEach(services.engines) { engine in
              SearchEngineLabel(engine: engine).tag(engine.id)
            }
          }
          .pickerStyle(.inline)
          .labelsHidden()
        }
      }
    }
    .settingsChrome(SettingsPage.searchEngine.title)
  }
}

struct ExperimentalPage: View {
  let services: any SettingsServices

  var body: some View {
    Form {
      if services.offers.pinchToSummarize {
        Section {
          SettingToggle(.pinchToSummarize, isOn: services.binding(.pageSummaries))
        } footer: {
          Text("Pinch in to summarize a page on this iPhone.")
            .textRole(.tiny)
        }
      }
    }
    .settingsChrome(SettingsPage.experimental.title)
  }
}
#endif
