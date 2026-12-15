// swift-tools-version:6.2
import PackageDescription

let strict: [SwiftSetting] = [
  .swiftLanguageMode(.v6),
  .defaultIsolation(MainActor.self),
  .enableUpcomingFeature("NonisolatedNonsendingByDefault"),
  .enableUpcomingFeature("InferIsolatedConformances"),
  .enableUpcomingFeature("MemberImportVisibility"),
  .enableUpcomingFeature("ExistentialAny"),
  .treatAllWarnings(as: .error),
]

let features = [
  "ArdiaBrowsing",
  "ArdiaDuo",
  "ArdiaWeb",
  "ArdiaSearch",
  "ArdiaStart",
  "ArdiaDeck",
  "ArdiaLibrary",
  "ArdiaPageMenu",
  "ArdiaSettings",
  "ArdiaOnboarding",
]

let phonon: Target.Dependency = .product(name: "ptts", package: "xn-ptts")

let featureDependencies: [String: [Target.Dependency]] = [
  "ArdiaBrowsing": ["ArdiaWeb"],
  "ArdiaDuo": ["ArdiaWeb"],
  "ArdiaWeb": ["ArdiaSystem", phonon],
]

let packageProducts: [Product] = (["ArdiaDesign", "ArdiaShell", "ArdiaSystem", "ArdiaIntegration"] + features).map { .library(name: $0, targets: [$0]) }

let coreTargets: [Target] = [
  .target(name: "ArdiaDesign", swiftSettings: strict),
  .target(name: "ArdiaShell", dependencies: ["ArdiaDesign"], swiftSettings: strict),
  .target(name: "ArdiaSystem", dependencies: ["ArdiaDesign"], swiftSettings: strict),
  .target(name: "ArdiaIntegration", dependencies: ["ArdiaDesign", "ArdiaShell", "ArdiaSystem"], swiftSettings: strict),
]

let featureTargets: [Target] = features.map {
  .target(name: $0, dependencies: ["ArdiaDesign", "ArdiaShell"] + featureDependencies[$0, default: []], swiftSettings: strict)
}

let testTargets: [Target] = [
  .testTarget(name: "ArdiaDesignTests", dependencies: ["ArdiaDesign"], swiftSettings: strict),
  .testTarget(name: "ArdiaShellTests", dependencies: ["ArdiaShell", "ArdiaDesign"], swiftSettings: strict),
  .testTarget(name: "ArdiaDeckTests", dependencies: ["ArdiaDeck", "ArdiaShell", "ArdiaDesign"], swiftSettings: strict),
  .testTarget(name: "ArdiaLibraryTests", dependencies: ["ArdiaLibrary", "ArdiaShell", "ArdiaDesign"], swiftSettings: strict),
  .testTarget(name: "ArdiaSearchTests", dependencies: ["ArdiaSearch", "ArdiaShell", "ArdiaDesign"], swiftSettings: strict),
  .testTarget(name: "ArdiaStartTests", dependencies: ["ArdiaStart", "ArdiaShell", "ArdiaDesign"], swiftSettings: strict),
  .testTarget(name: "ArdiaPageMenuTests", dependencies: ["ArdiaPageMenu", "ArdiaShell"], swiftSettings: strict),
  .testTarget(name: "ArdiaSettingsTests", dependencies: ["ArdiaSettings", "ArdiaShell"], swiftSettings: strict),
  .testTarget(name: "ArdiaOnboardingTests", dependencies: ["ArdiaOnboarding", "ArdiaShell"], swiftSettings: strict),
  .testTarget(name: "ArdiaSystemTests", dependencies: ["ArdiaSystem", "ArdiaIntegration", "ArdiaShell"], swiftSettings: strict),
  .testTarget(name: "ArdiaWebTests", dependencies: ["ArdiaWeb", "ArdiaShell"], swiftSettings: strict),
  .testTarget(name: "ArdiaDuoTests", dependencies: ["ArdiaDuo", "ArdiaShell", "ArdiaDesign"], swiftSettings: strict),
  .testTarget(name: "ArdiaBrowsingTests", dependencies: ["ArdiaBrowsing", "ArdiaWeb", "ArdiaDesign"], swiftSettings: strict),
]

let packageDependencies: [Package.Dependency] = [.package(url: "https://github.com/gradium-ai/xn-ptts.git", exact: "0.7.1")]

let package = Package(
  name: "ArdiaUI",
  platforms: [.iOS("26.0"), .macOS("27.0")],
  products: packageProducts,
  dependencies: packageDependencies,
  targets: coreTargets + featureTargets + testTargets
)
