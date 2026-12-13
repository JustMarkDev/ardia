import AppIntents
import ArdiaIntegration

struct ArdiaAppIntents: AppIntentsPackage {
  static var includedPackages: [any AppIntentsPackage.Type] { [ArdiaIntegrationIntents.self] }
}
