#if os(iOS)
import ArdiaDesign
import SwiftUI

struct DefaultBrowserPage: View {
  let services: any SettingsServices
  var metrics = SettingsTileMetrics()
  @Environment(\.settingsActions) private var actions

  var body: some View {
    let isDefault = services.offers.isDefaultBrowser
    let inset = Spacing.page + metrics.titleInset
    ScrollView {
      VStack(spacing: Spacing.large) {
        VStack(spacing: Spacing.tight) {
          Text(isDefault ? String(localized: "Ardia Is Your Default Browser") : String(localized: "Make Ardia Your Default Browser"))
            .textRole(.heading)
            .multilineTextAlignment(.center)
          Text(isDefault ? String(localized: "Links from other apps open in Ardia.") : String(localized: "Links from other apps will open in Ardia."))
            .textRole(.tiny)
            .foregroundStyle(SemanticColor.supporting.scheme.style)
            .multilineTextAlignment(.center)
        }
        if !isDefault {
          VStack(alignment: .leading, spacing: 0) {
            TileLabel(title: String(localized: "1. Open Ardia in Settings"), systemImage: "gearshape.fill", tint: SettingsTint.neutral)
              .padding(.horizontal, Spacing.page)
              .padding(.vertical, Spacing.small)
            Divider().padding(.leading, inset)
            TileLabel(title: String(localized: "2. Tap Default Browser App"), systemImage: "hand.point.up.left.fill", tint: SettingsTint.blue)
              .padding(.horizontal, Spacing.page)
              .padding(.vertical, Spacing.small)
            Divider().padding(.leading, inset)
            TileLabel(title: String(localized: "3. Select Ardia"), systemImage: SettingsPage.appIcon.tile.systemImage, tint: SettingsTint.indigo, appIcon: services.appIcon)
              .padding(.horizontal, Spacing.page)
              .padding(.vertical, Spacing.small)
          }
          .frame(maxWidth: .infinity, alignment: .leading)
          .background(SemanticColor.panel.color, in: .rect(cornerRadius: Radius.card, style: .continuous))
          Button { actions.run(.openDefaultBrowserSettings) } label: {
            Text("Open Ardia in Settings").lineLimit(nil).multilineTextAlignment(.center)
          }
          .buttonStyle(.ardia(.primary, fullWidth: true))
        }
      }
      .padding(.horizontal, Spacing.medium)
      .padding(.top, Spacing.large)
      .padding(.bottom, Spacing.section)
    }
    .settingsChrome(SettingsPage.defaultBrowser.title)
  }
}

struct PasswordsPage: View {
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  let services: any SettingsServices
  @Environment(\.settingsActions) private var actions

  var body: some View {
    let state = services.passwords
    Form {
      if state.supported {
        Section {
          Toggle(isOn: Binding(get: { state.enabled }, set: { actions.run(.setPasswordsEnabled($0)) })) {
            TileLabel(title: String(localized: "Fill Passwords"), systemImage: SettingsPage.passwords.tile.systemImage, tint: SettingsTint.blue, detail: SettingsCopy.passwordsReady(state))
          }
        } footer: {
          Text(SettingsCopy.passwordsFillFooter)
            .textRole(.tiny)
        }
        if state.enabled {
          Section {
            Toggle(isOn: Binding(get: { state.offerToSave }, set: { actions.run(.setOfferToSave($0)) })) {
              TileLabel(title: String(localized: "Offer to Save Passwords"), systemImage: "square.and.arrow.down.fill", tint: SettingsTint.green)
            }
            if state.neverSaved > 0 {
              SettingsActionRow(title: String(localized: "Clear Never-Saved Sites"), systemImage: "trash.fill") { actions.run(.clearNeverSaved) }
            }
          } footer: {
            Text(SettingsCopy.offerToSaveFooter(neverSaved: state.neverSaved))
              .textRole(.tiny)
          }
        }
      }
    }
    .animation(reduceMotion ? nil : Motion.layout.animation, value: state.enabled)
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
          AppIconImage(icon: services.appIcon, side: 72).shadow(color: .black.opacity(0.12), radius: 10, y: 4)
          Text("Ardia").textRole(.heading)
          Text(services.appVersion).textRole(.tiny).foregroundStyle(SemanticColor.supporting.scheme.style).textSelection(.enabled)
        }
        .frame(maxWidth: .infinity)
        .listRowBackground(Color.clear)
      }
      Section {
        ExternalLinkRow(title: "ardia.dev", systemImage: "globe") { actions.run(.openInNewTab("https://ardia.dev")) }
        ExternalLinkRow(title: String(localized: "Release Notes"), systemImage: "doc.text.fill") { actions.run(.openInNewTab("https://ardia.dev/release-notes")) }
        ExternalLinkRow(title: String(localized: "Source Code"), systemImage: "chevron.left.forwardslash.chevron.right") { actions.run(.openInNewTab("https://github.com/ardia-browser/ardia")) }
      } footer: {
        Text("No account needed. Data stays on your devices and in iCloud Drive.")
          .textRole(.tiny)
      }
      Section {
        SettingsPageLink(page: .licenses)
      }
      if let designSystemGallery {
        Section(String(localized: "Debug")) {
          NavigationLink {
            designSystemGallery.view()
          } label: {
            TileLabel(title: String(localized: "Design System"), systemImage: "paintpalette.fill", tint: SettingsTint.indigo)
          }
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
      Section {
        ForEach(Self.credits, id: \.0) { credit in
          LabeledContent(credit.0, value: credit.1)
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
        Text("A random ID from this iPhone, plus the app and iOS versions.")
          .textRole(.tiny)
      }
      Section(String(localized: "Usage")) {
        Text(syncs ? String(localized: "Daily counts of tabs you open, search, archive, pin to your Mac or send to another device.") : String(localized: "Daily counts of tabs you open, search or archive."))
          .textRole(.tiny)
        Text("Which settings you change, without their values.")
          .textRole(.tiny)
      }
      Section {
        Text("Crashes, without page addresses or titles.")
          .textRole(.tiny)
      } header: {
        Text("Problems")
      } footer: {
        Text("Data goes only to ardia.dev with a random ID. Turning off sharing deletes unsent data. This setting doesn’t sync.")
          .textRole(.tiny)
      }
    }
    .settingsChrome(SettingsPage.whatsSent.title)
  }
}
#endif
