import AppIntents
import ArdiaSystem

struct ArdiaWidgetIntents: AppIntentsPackage {
  static var includedPackages: [any AppIntentsPackage.Type] { [ArdiaSystemIntents.self] }
}
