#if os(iOS)
  import ArdiaSystem
  import UIKit

  public enum QuickActions {
    public static func publish(voiceAvailable: Bool) {
      UIApplication.shared.shortcutItems = QuickAction.dynamic(voiceAvailable: voiceAvailable).map { action in
        UIApplicationShortcutItem(
          type: action.rawValue,
          localizedTitle: String(localized: action.title),
          localizedSubtitle: nil,
          icon: UIApplicationShortcutIcon(systemImageName: action.symbol)
        )
      }
    }

    public static func sceneConfiguration(for session: UISceneSession) -> UISceneConfiguration {
      let configuration = UISceneConfiguration(name: nil, sessionRole: session.role)
      if session.role == .windowApplication {
        configuration.delegateClass = SystemSceneDelegate.self
      }
      return configuration
    }
  }

  public final class SystemSceneDelegate: NSObject, UIWindowSceneDelegate {
    public func scene(_ scene: UIScene, willConnectTo session: UISceneSession, options connectionOptions: UIScene.ConnectionOptions) {
      guard let item = connectionOptions.shortcutItem, let action = QuickAction(type: item.type) else { return }
      Task { @MainActor in SystemIntegration.current?.perform(action) }
    }

    public func windowScene(_ windowScene: UIWindowScene, performActionFor shortcutItem: UIApplicationShortcutItem) async -> Bool {
      guard let action = QuickAction(type: shortcutItem.type), let integration = SystemIntegration.current else { return false }
      integration.perform(action)
      return true
    }

    public func sceneDidBecomeActive(_ scene: UIScene) {
      SystemIntegration.current?.sceneDidBecomeActive()
    }

    public func sceneWillResignActive(_ scene: UIScene) {
      SystemIntegration.current?.sceneWillResignActive()
    }
  }
#else
  public enum QuickActions {
    public static func publish(voiceAvailable: Bool) {}
  }
#endif
