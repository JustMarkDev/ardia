#if os(iOS)
  import SwiftUI

  public enum SystemDebugRoute: String, CaseIterable, Sendable {
    case share
    case shareMany = "share-many"
    case shareMac = "share-mac"
    case shareNotPaired = "share-not-paired"
    case shareOffline = "share-offline"
    case shareLinks = "share-links"
    case shareRefused = "share-refused"
    case action
    case widgets
    case lockScreen = "lock-screen"
    case designSystem = "design-system"

    public static let argument = "-ArdiaSystemScreen"

    public init?(arguments: [String]) {
      guard let index = arguments.firstIndex(of: Self.argument), arguments.indices.contains(index + 1) else { return nil }
      self.init(rawValue: arguments[index + 1])
    }
  }

  public struct SystemDebugScreen: View {
    let route: SystemDebugRoute
    @State private var showsSheet = true
    @State private var model: ShareSheetModel

    public init(route: SystemDebugRoute) {
      self.route = route
      let model = ShareSheetModel(outbox: DiscardingOutbox(), open: { _ in false }, finish: {}, cancel: {}, signal: {})
      switch route {
      case .shareMany: model.show(SystemDemo.lisbon, snapshot: SystemDemo.manySnapshot)
      case .shareMac: model.show(SystemDemo.lisbon, snapshot: SystemDemo.spacelessSnapshot)
      case .shareNotPaired: model.show(SystemDemo.lisbon, snapshot: .empty)
      case .shareLinks: model.show(SystemDemo.links, snapshot: SystemDemo.snapshot)
      case .shareRefused: model.show(SharedItem(content: .refused(scheme: "javascript")), snapshot: SystemDemo.snapshot)
      case .shareOffline:
        model.show(SystemDemo.lisbon, snapshot: SystemDemo.snapshot)
        model.setOffline(true)
      default: model.show(SystemDemo.lisbon, snapshot: SystemDemo.snapshot)
      }
      _model = State(initialValue: model)
    }

    public var body: some View {
      switch route {
      case .action:
        ZStack {
          Color(uiColor: .systemGroupedBackground).ignoresSafeArea()
          OpenFallbackView(fallback: .opensLater) {}
        }
      case .widgets:
        WidgetGallery()
      case .lockScreen:
        LockScreenGallery()
      case .designSystem:
        NavigationStack { DesignSystemGallery() }
      default:
        Color(uiColor: .systemGray3)
          .ignoresSafeArea()
          .sheet(isPresented: $showsSheet) {
            ShareSheetView(model: model, icon: DemoFavicon.image)
              .interactiveDismissDisabled()
          }
      }
    }
  }
#endif
