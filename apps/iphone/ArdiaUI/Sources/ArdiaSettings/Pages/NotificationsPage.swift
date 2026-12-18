#if os(iOS)
import ArdiaDesign
import SwiftUI

struct NotificationsPage: View {
  let services: any SettingsServices
  @Environment(\.settingsActions) private var actions

  var body: some View {
    let state = services.notifications
    Form {
      if state.access == .denied {
        Section {
          LabeledContent {
            Text("Off")
          } label: {
            TileLabel(title: String(localized: "Allow Notifications"), systemImage: "bell.slash.fill", tint: SettingsTint.red)
          }
          SettingsActionRow(title: String(localized: "Open Settings"), systemImage: "gearshape.fill") { actions.run(.openNotificationSettings) }
        }
      }
      Section {
        ForEach(state.kinds(services.offers)) { kind in
          Toggle(isOn: Binding(get: { state.isOn(kind) }, set: { actions.run(.setNotifications(kind, $0)) })) {
            switch kind {
            case .downloads: TileLabel(title: kind.title, systemImage: "arrow.down.circle.fill", tint: SettingsTint.green)
            case .macTabs: TileLabel(title: kind.title, systemImage: "macbook", tint: SettingsTint.blue)
            }
          }
        }
      }
      .disabled(state.access == .denied)
    }
    .settingsChrome(SettingsPage.notifications.title)
  }
}

#Preview("Allowed") {
  NavigationStack { NotificationsPage(services: DemoSettingsServices.named("default")) }
}

#Preview("Off in Settings") {
  NavigationStack { NotificationsPage(services: DemoSettingsServices.named("notificationsOff")) }
}
#endif
