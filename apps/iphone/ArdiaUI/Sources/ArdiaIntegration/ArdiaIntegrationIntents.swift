import AppIntents
import ArdiaSystem

public nonisolated struct ArdiaIntegrationIntents: AppIntentsPackage {
  public static var includedPackages: [any AppIntentsPackage.Type] { [ArdiaSystemIntents.self] }
}
