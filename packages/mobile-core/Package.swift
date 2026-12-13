// swift-tools-version: 6.2
import PackageDescription

let package = Package(
    name: "ArdiaMobileCore",
    platforms: [.iOS(.v18), .macOS(.v15)],
    products: [
        .library(name: "ArdiaCoreKit", targets: ["ArdiaCoreKit"]),
    ],
    targets: [
        .binaryTarget(name: "ArdiaMobileFFI", path: "ArdiaMobileFFI.xcframework"),
        .target(
            name: "ArdiaMobile",
            dependencies: ["ArdiaMobileFFI"],
            path: "Sources/ArdiaMobile",
            swiftSettings: [.swiftLanguageMode(.v6)],
            linkerSettings: [.linkedFramework("Security")]
        ),
        .target(
            name: "ArdiaCoreKit",
            dependencies: ["ArdiaMobile"],
            path: "Sources/ArdiaCoreKit",
            swiftSettings: [.swiftLanguageMode(.v6)]
        ),
        .testTarget(
            name: "ArdiaCoreKitTests",
            dependencies: ["ArdiaCoreKit"],
            path: "Tests/ArdiaCoreKitTests",
            swiftSettings: [.swiftLanguageMode(.v6)]
        ),
    ]
)
