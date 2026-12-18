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
        Picker(selection: services.choiceBinding(.appLinks, as: AppLinks.self)) {
          ForEach(AppLinks.allCases) { Text($0.title).tag($0) }
        } label: {
          TileLabel(title: String(localized: "Open App Links In"), systemImage: "link", tint: SettingsTint.blue)
        }
        .pickerStyle(.menu)
        .tint(SemanticColor.supporting.color)
        SettingsPageLink(page: .airTraffic)
      } header: {
        Text("Links")
      } footer: {
        Text(SettingsCopy.linksFooter)
          .textRole(.tiny)
      }
      Section(String(localized: "Browsing")) {
        Picker(selection: services.choiceBinding(.swipeNavigation, as: SwipeNavigation.self)) {
          ForEach(SwipeNavigation.allCases) { Text($0.title).tag($0) }
        } label: {
          TileLabel(title: String(localized: "Swipe to Navigate"), systemImage: "hand.draw.fill", tint: SettingsTint.blue)
        }
        .pickerStyle(.menu)
        .tint(SemanticColor.supporting.color)
        Toggle(isOn: services.binding(.collapseBottomBar)) {
          TileLabel(title: String(localized: "Collapse Bottom Bar"), systemImage: "chevron.down.square.fill", tint: SettingsTint.blue)
        }
        Picker(selection: services.choiceBinding(.nightShade, as: NightShadeMode.self)) {
          ForEach(NightShadeMode.allCases) { Text($0.title).tag($0) }
        } label: {
          TileLabel(title: String(localized: "Night Shade"), systemImage: "moon.fill", tint: SettingsTint.indigo)
        }
        .pickerStyle(.menu)
        .tint(SemanticColor.supporting.color)
        SettingsPageLink(page: .notifications)
        if services.offers.pinchToSummarize {
          Toggle(isOn: services.binding(.pageSummaries)) {
            TileLabel(title: String(localized: "Pinch to Summarize"), systemImage: "sparkles", tint: SettingsTint.purple)
          }
        }
      }
      Section(String(localized: "About")) {
        SettingsActionRow(title: String(localized: "Set Up Ardia Again"), systemImage: "arrow.counterclockwise") { actions.run(.setUpAgain) }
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
        Toggle(isOn: services.binding(.blockingAds)) {
          TileLabel(title: String(localized: "Block Ads"), systemImage: "hand.raised.fill", tint: SettingsTint.red)
        }
        Toggle(isOn: services.binding(.blockingTrackers)) {
          TileLabel(title: String(localized: "Block Trackers"), systemImage: "eye.slash.fill", tint: SettingsTint.purple)
        }
        Toggle(isOn: services.binding(.blockingCookieBanners)) {
          TileLabel(title: String(localized: "Block Cookie Banners"), systemImage: "rectangle.slash.fill", tint: SettingsTint.orange)
        }
        SettingsPageLink(page: .filterLists, value: services.filterLists.filter(\.isOn).count.formatted())
        SettingsPageLink(page: .trustedSites, value: SettingsCopy.trustedValue(services.trustedHosts))
      }
      Section {
        SettingsPageLink(page: .clearData)
        Toggle(isOn: services.binding(.clearDataOnExit)) {
          TileLabel(title: String(localized: "Clear Data on Exit"), systemImage: "rectangle.portrait.and.arrow.right", tint: SettingsTint.red)
        }
      } header: {
        Text("Browsing Data")
      } footer: {
        Text(SettingsCopy.clearOnExitDetail)
          .textRole(.tiny)
      }
      Section(String(localized: "Usage Stats")) {
        Toggle(isOn: services.binding(.telemetrySharing)) {
          TileLabel(title: String(localized: "Anonymous Stats"), systemImage: "chart.bar.fill", tint: SettingsTint.blue)
        }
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
        Picker(selection: Binding(
          get: { services.bool(.deckGrid) ? TabViewStyle.grid : .stack },
          set: { services.setBool(.deckGrid, $0 == .grid) }
        )) {
          ForEach(TabViewStyle.allCases) { Text($0.title).tag($0) }
        } label: {
          TileLabel(title: String(localized: "Tab View"), systemImage: services.bool(.deckGrid) ? "square.grid.2x2.fill" : "square.stack.fill", tint: SettingsTint.orange)
        }
        .pickerStyle(.menu)
        .tint(SemanticColor.supporting.color)
        Picker(selection: services.choiceBinding(.autoArchiveInterval, as: TabArchiveInterval.self)) {
          ForEach(TabArchiveInterval.allCases) { Text($0.title).tag($0) }
        } label: {
          TileLabel(title: String(localized: "Archive Inactive Tabs"), systemImage: "clock.arrow.circlepath", tint: SettingsTint.orange)
        }
        .pickerStyle(.menu)
        .tint(SemanticColor.supporting.color)
        Button {
          actions.open(.archive)
        } label: {
          HStack {
            TileLabel(title: String(localized: "Archived Tabs"), systemImage: "archivebox.fill", tint: SettingsTint.orange)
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
      }
      Section {
        SettingsActionRow(title: String(localized: "Export Open Tabs"), systemImage: "square.and.arrow.up") { actions.run(.exportTabs) }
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
        Toggle(isOn: services.binding(.keepsPlaying)) {
          TileLabel(title: String(localized: "Keep Playing in the Background"), systemImage: "play.fill", tint: SettingsTint.green)
        }
        Toggle(isOn: services.binding(.miniPlayer)) {
          TileLabel(title: String(localized: "Mini Player"), systemImage: "pip.fill", tint: SettingsTint.green)
        }
        if services.bool(.miniPlayer) {
          Toggle(isOn: services.binding(.autoPictureInPicture)) {
            TileLabel(title: String(localized: "Pop Out Video When Switching Tabs"), systemImage: "pip.enter", tint: SettingsTint.green)
          }
        }
        if services.offers.spacesSplit, services.bool(.miniPlayer) {
          Toggle(isOn: services.binding(.miniPlayerEverySpace)) {
            TileLabel(title: String(localized: "Show in Every Space"), systemImage: "square.stack.3d.up.fill", tint: SettingsTint.purple)
          }
        }
        Picker(selection: Binding(
          get: { SkipLength(rawValue: Int(services.number(.mediaSkipSeconds))) ?? .fifteen },
          set: { services.set(.mediaSkipSeconds, to: .number(Double($0.rawValue))) }
        )) {
          ForEach(SkipLength.allCases) { Text($0.title).tag($0) }
        } label: {
          TileLabel(title: String(localized: "Skip Length"), systemImage: "forward.fill", tint: SettingsTint.blue)
        }
        .pickerStyle(.menu)
        .tint(SemanticColor.supporting.color)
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
        Toggle(isOn: services.binding(.searchSuggestions)) {
          TileLabel(title: String(localized: "Search Engine Suggestions"), systemImage: "text.magnifyingglass", tint: SettingsTint.blue)
        }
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
          Toggle(isOn: services.binding(.pageSummaries)) {
            TileLabel(title: String(localized: "Pinch to Summarize"), systemImage: "sparkles", tint: SettingsTint.purple)
          }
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
