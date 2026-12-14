#if os(iOS)
import ArdiaDesign
import SwiftUI

struct DefaultBrowserPage: View {
  let services: any SettingsServices
  @Environment(\.settingsActions) private var actions

  var body: some View {
    let isDefault = services.offers.isDefaultBrowser
    ScrollView {
      VStack(spacing: Spacing.large) {
        VStack(spacing: Spacing.tight) {
          Text(isDefault ? String(localized: "Ardia Is Your Default Browser") : String(localized: "Make Ardia Your Default Browser"))
            .font(.title2.bold())
            .multilineTextAlignment(.center)
          Text(isDefault ? String(localized: "Links from other apps open in Ardia.") : String(localized: "Links from other apps will open in Ardia."))
            .foregroundStyle(.secondary)
            .multilineTextAlignment(.center)
        }
        if !isDefault {
          VStack(spacing: 0) {
            step(String(localized: "1. Open Ardia in Settings")) { SettingsIconTile(systemImage: "gearshape.fill", tint: SettingsTint.neutral) }
            Divider().padding(.leading, 56)
            step(String(localized: "2. Tap Default Browser App")) {
              Image(systemName: "hand.point.up.left.fill").font(.body).foregroundStyle(.tint).frame(width: SettingsIconTile.side)
            }
            Divider().padding(.leading, 56)
            step(String(localized: "3. Select Ardia")) { AppIconImage(side: SettingsIconTile.side) }
          }
          .background(Color(.secondarySystemGroupedBackground), in: .rect(cornerRadius: Radius.card, style: .continuous))
          Button { actions.run(.openDefaultBrowserSettings) } label: {
            Text("Open Ardia in Settings").font(.body.weight(.semibold)).frame(maxWidth: .infinity)
          }
          .buttonStyle(.borderedProminent)
          .controlSize(.large)
          .buttonBorderShape(.capsule)
        }
      }
      .padding(.horizontal, Spacing.medium)
      .padding(.top, Spacing.large)
      .padding(.bottom, Spacing.section)
    }
    .settingsChrome(SettingsPage.defaultBrowser.title)
  }

  private func step(_ title: String, @ViewBuilder icon: () -> some View) -> some View {
    HStack(spacing: 15) {
      icon().frame(width: SettingsIconTile.side)
      Text(title)
      Spacer(minLength: 0)
    }
    .padding(.horizontal, Spacing.page)
    .padding(.vertical, Spacing.hairline)
    .frame(minHeight: 52)
    .accessibilityElement(children: .combine)
  }
}

struct PasswordsPage: View {
  let services: any SettingsServices
  @Environment(\.settingsActions) private var actions

  var body: some View {
    let state = services.passwords
    Form {
      if state.supported {
        Section {
          Toggle(isOn: Binding(get: { state.enabled }, set: { actions.run(.setPasswordsEnabled($0)) })) {
            DescriptionLabel(title: String(localized: "Fill Passwords from Your Mac"), detail: SettingsCopy.passwordsReady(state))
          }
        } footer: {
          Text(SettingsCopy.passwordsFillFooter)
        }
        if state.enabled {
          Section {
            Toggle(String(localized: "Offer to Save Passwords"), isOn: Binding(get: { state.offerToSave }, set: { actions.run(.setOfferToSave($0)) }))
            if state.neverSaved > 0 {
              Button(String(localized: "Clear Never-Saved Sites")) { actions.run(.clearNeverSaved) }
            }
          } footer: {
            Text(SettingsCopy.offerToSaveFooter(neverSaved: state.neverSaved))
          }
        }
      }
    }
    .settingsChrome(SettingsPage.passwords.title)
  }
}

struct AboutPage: View {
  let services: any SettingsServices
  @Environment(\.settingsActions) private var actions
  @Environment(\.designSystemGallery) private var designSystemGallery

  var body: some View {
    Form {
      Section {
        VStack(spacing: Spacing.tight) {
          AppIconImage(side: 72).shadow(color: .black.opacity(0.12), radius: 10, y: 4)
          Text("Ardia").font(.title2.bold())
          Text(services.appVersion).font(.subheadline).foregroundStyle(.secondary).textSelection(.enabled)
        }
        .frame(maxWidth: .infinity)
        .listRowBackground(Color.clear)
      }
      Section {
        ExternalLinkRow(title: "ardia.dev") { actions.run(.openInNewTab("https://ardia.dev")) }
        ExternalLinkRow(title: String(localized: "Release Notes")) { actions.run(.openInNewTab("https://ardia.dev/release-notes")) }
        ExternalLinkRow(title: String(localized: "Source Code")) { actions.run(.openInNewTab("https://github.com/ardia-browser/ardia")) }
      } footer: {
        Text("No accounts. Your data stays on your devices and in your iCloud Drive.")
      }
      Section {
        NavigationLink(SettingsPage.licenses.title, value: SettingsPage.licenses)
      }
      if let designSystemGallery {
        Section(String(localized: "Debug")) {
          NavigationLink(String(localized: "Design System")) { designSystemGallery.view() }
        }
      }
    }
    .settingsChrome(SettingsPage.about.title)
  }
}

struct LicensesPage: View {
  private static let credits: [(String, String)] = [
    ("Chromium", "BSD 3-Clause"), ("uBlock Origin filters", "GPL-3.0"), ("EasyList", "GPL-3.0 / CC BY-SA 3.0"),
    ("SQLite", "Public Domain"), ("UniFFI", "MPL-2.0"),
  ]

  var body: some View {
    Form {
      ForEach(Self.credits, id: \.0) { credit in
        Section(credit.0) {
          LabeledContent(String(localized: "License"), value: credit.1)
        }
      }
    }
    .settingsChrome(SettingsPage.licenses.title)
  }
}

struct WhatsSentPage: View {
  let syncs: Bool

  var body: some View {
    Form {
      Section(String(localized: "With Everything")) {
        Text("A random ID made on this iPhone, the app version, and the iOS version.")
      }
      Section(String(localized: "Usage")) {
        Text(syncs ? String(localized: "How many tabs you open, search, archive, pinned to your Mac, or sent to another device, counted per day.") : String(localized: "How many tabs you open, search or archive, counted per day."))
        Text("Which settings you change, without what you change them to.")
      }
      Section {
        Text("Crashes, without page addresses or titles.")
      } header: {
        Text("Problems")
      } footer: {
        Text("Sent to ardia.dev with a random ID, never to third parties. Turning sharing off deletes what hasn’t been sent. This setting doesn’t sync.")
      }
    }
    .settingsChrome(SettingsPage.whatsSent.title)
  }
}
#endif
