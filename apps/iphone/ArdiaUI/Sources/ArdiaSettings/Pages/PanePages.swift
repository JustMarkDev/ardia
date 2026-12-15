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
      if SettingsPage.defaultBrowser.isOffered(services.offers) {
        Section {
          NavigationLink(SettingsPage.defaultBrowser.title, value: SettingsPage.defaultBrowser)
        }
      }
      Section {
        Picker(String(localized: "Open App Links In"), selection: services.choiceBinding(.appLinks, as: AppLinks.self)) {
          ForEach(AppLinks.allCases) { Text($0.title).tag($0) }
        }
        .pickerStyle(.menu)
        .tint(.secondary)
      } footer: {
        Text(SettingsCopy.linksFooter)
      }
      Section {
        NavigationLink(SettingsPage.notifications.title, value: SettingsPage.notifications)
      }
      Section {
        NavigationLink(SettingsPage.clearData.title, value: SettingsPage.clearData)
        Toggle(String(localized: "Clear Data on Exit"), isOn: services.binding(.clearDataOnExit))
      } header: {
        Text("Privacy")
      } footer: {
        Text(SettingsCopy.clearOnExitDetail)
      }
      Section {
        Toggle(String(localized: "Share Anonymous Usage Stats"), isOn: services.binding(.telemetrySharing))
        NavigationLink(SettingsPage.whatsSent.title, value: SettingsPage.whatsSent)
      }
      Section {
        Button(String(localized: "Set Up Ardia Again")) { actions.run(.setUpAgain) }
        NavigationLink(SettingsPage.about.title, value: SettingsPage.about)
      }
    }
    .settingsChrome(SettingsPage.general.title)
  }
}

struct TabsPage: View {
  let services: any SettingsServices
  @Environment(\.settingsActions) private var actions

  var body: some View {
    Form {
      Section {
        Picker(String(localized: "Tab View"), selection: Binding(
          get: { services.bool(.deckGrid) ? TabViewStyle.grid : .stack },
          set: { services.setBool(.deckGrid, $0 == .grid) }
        )) {
          ForEach(TabViewStyle.allCases) { Text($0.title).tag($0) }
        }
        .pickerStyle(.inline)
        .labelsHidden()
      } header: {
        Text("Tab View")
      }
      Section {
        Picker(String(localized: "Archive Inactive Tabs"), selection: services.choiceBinding(.autoArchiveInterval, as: TabArchiveInterval.self)) {
          ForEach(TabArchiveInterval.allCases) { Text($0.title).tag($0) }
        }
        .pickerStyle(.menu)
        .tint(.secondary)
        Button {
          actions.open(.archive)
        } label: {
          HStack {
            Text("Archived Tabs")
              .foregroundStyle(.primary)
            Spacer()
            Image(systemName: "chevron.forward")
              .font(.footnote.weight(.semibold))
              .foregroundStyle(.tertiary)
              .accessibilityHidden(true)
          }
          .contentShape(.rect)
        }
        .tint(.primary)
        .accessibilityHint(Text("Opens your archived tabs"))
      }
      Section {
        Button(String(localized: "Export Open Tabs")) { actions.run(.exportTabs) }
      }
    }
    .settingsChrome(SettingsPage.tabs.title)
  }
}

struct PictureInPicturePage: View {
  let services: any SettingsServices

  var body: some View {
    Form {
      Section {
        Toggle(String(localized: "Keep Playing in the Background"), isOn: services.binding(.keepsPlaying))
        Toggle(String(localized: "Mini Player"), isOn: services.binding(.miniPlayer))
        if services.offers.spacesSplit, services.bool(.miniPlayer) {
          Toggle(String(localized: "Show in Every Space"), isOn: services.binding(.miniPlayerEverySpace))
        }
        Picker(String(localized: "Skip Length"), selection: Binding(
          get: { SkipLength(rawValue: Int(services.number(.mediaSkipSeconds))) ?? .fifteen },
          set: { services.set(.mediaSkipSeconds, to: .number(Double($0.rawValue))) }
        )) {
          ForEach(SkipLength.allCases) { Text($0.title).tag($0) }
        }
        .pickerStyle(.menu)
        .tint(.secondary)
      }
    }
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
        NavigationLink(value: SettingsPage.searchEngine) {
          LabeledContent(SettingsPage.searchEngine.title, value: services.syncedEngine ?? SettingsCopy.searchEngineName(services.text(.searchEngine) ?? "google", engines: services.engines))
        }
        Toggle(String(localized: "Search Engine Suggestions"), isOn: services.binding(.searchSuggestions))
      }
      Section {
        NavigationLink {
          CustomSiteSearchesPage(core: model.core)
        } label: {
          LabeledContent(SiteSearchCopy.title, value: SiteSearchCopy.summary(siteSearchCount))
        }
      } footer: {
        Text(SiteSearchCopy.footer)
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
          LabeledContent(String(localized: "From Your Mac"), value: synced)
        }
      } else {
        Section {
          Picker(SettingsPage.searchEngine.title, selection: Binding(
            get: { services.text(.searchEngine) ?? "google" },
            set: { services.set(.searchEngine, to: .text($0)) }
          )) {
            ForEach(services.engines) { Text($0.name).tag($0.id) }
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
          Toggle(String(localized: "Pinch to Summarize"), isOn: services.binding(.pageSummaries))
        } footer: {
          Text("Pinch in on a page for a short summary, written on this iPhone.")
        }
      }
    }
    .settingsChrome(SettingsPage.experimental.title)
  }
}
#endif
