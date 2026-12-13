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

let ui = ["ArdiaDesign", "ArdiaShell", "ArdiaSystem", "ArdiaWeb", "ArdiaDeck", "ArdiaLibrary", "ArdiaSettings", "ArdiaOnboarding"]

let package = Package(
  name: "ArdiaRuntime",
  platforms: [.iOS("26.0")],
  products: [.library(name: "ArdiaRuntime", targets: ["ArdiaRuntime"])],
  dependencies: [
    .package(path: "../ArdiaUI"),
    .package(path: "../../../packages/mobile-core"),
  ],
  targets: [
    .target(
      name: "ArdiaRuntime",
      dependencies: ui.map { .product(name: $0, package: "ArdiaUI") } + [.product(name: "ArdiaCoreKit", package: "mobile-core")],
      swiftSettings: strict
    ),
    .testTarget(
      name: "ArdiaRuntimeTests",
      dependencies: ["ArdiaRuntime", .product(name: "ArdiaCoreKit", package: "mobile-core")] + ui.map { .product(name: $0, package: "ArdiaUI") },
      swiftSettings: strict
    ),
  ]
)
