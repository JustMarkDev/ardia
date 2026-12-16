// swift-tools-version:6.2
import PackageDescription

let package = Package(
  name: "ArdiaKit",
  platforms: [.iOS("26.0"), .macOS("26.0")],
  products: [
    .library(name: "ArdiaShared", targets: ["ArdiaShared"]),
    .library(name: "ArdiaSync", targets: ["ArdiaSync"]),
    .library(name: "ArdiaPasswords", targets: ["ArdiaPasswords"]),
    .library(name: "ArdiaBrowser", targets: ["ArdiaBrowser"]),
    .library(name: "ArdiaDesign", targets: ["ArdiaDesign"]),
  ],
  dependencies: [
    .package(name: "ArdiaSyncCore", path: "../../../sync"),
  ],
  targets: [
    .target(name: "ArdiaShared", resources: [.copy("Scripts")]),
    .target(name: "ArdiaPasswords"),
    .target(name: "ArdiaSync", dependencies: ["ArdiaShared", "ArdiaPasswords", .product(name: "ArdiaSyncCore", package: "ArdiaSyncCore")]),
    .target(name: "ArdiaBrowser", dependencies: ["ArdiaShared", "ArdiaSync"], resources: [.copy("Blocking/FilterListCatalog.json"), .copy("Blocking/Scriptlets/ardia-scriptlets.js")]),
    .target(name: "ArdiaDesign", dependencies: ["ArdiaBrowser", "ArdiaSync"]),
    .testTarget(name: "ArdiaSharedTests", dependencies: ["ArdiaShared"]),
    .testTarget(name: "ArdiaSyncTests", dependencies: ["ArdiaDesign", "ArdiaSync", "ArdiaPasswords", .product(name: "ArdiaSyncCore", package: "ArdiaSyncCore")]),
    .testTarget(name: "ArdiaPasswordsTests", dependencies: ["ArdiaPasswords"]),
    .testTarget(name: "ArdiaBrowserTests", dependencies: ["ArdiaBrowser"]),
    .testTarget(name: "ArdiaDesignTests", dependencies: ["ArdiaDesign"]),
  ]
)
