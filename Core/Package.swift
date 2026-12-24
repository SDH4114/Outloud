// swift-tools-version: 6.2
import PackageDescription

// Apart from the app so that its tests build without MLX, in seconds: `swift test --package-path Core`.
let package = Package(
    name: "NatterCore",
    platforms: [.macOS(.v26)],
    products: [.library(name: "NatterCore", targets: ["NatterCore"])],
    targets: [
        .target(name: "NatterCore"),
        .testTarget(name: "NatterCoreTests", dependencies: ["NatterCore"]),
    ]
)
