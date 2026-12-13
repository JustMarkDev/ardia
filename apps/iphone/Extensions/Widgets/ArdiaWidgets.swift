import SwiftUI
import WidgetKit

@main
struct ArdiaWidgets: WidgetBundle {
  var body: some Widget {
    SearchWidget()
    MacTabsWidget()
    RecentTabsWidget()
    PinnedSitesWidget()
    SearchLockScreenWidget()
    SearchLockScreenRectangularWidget()
    VoiceSearchLockScreenWidget()
    SearchControl()
    VoiceSearchControl()
    IncognitoTabControl()
    OpenWebsiteControl()
    DownloadActivityWidget()
  }
}
