// swift-tools-version: 6.2
import PackageDescription

// Apart from the app so that its tests build without MLX, in seconds: `swift test --package-path Core`.
let package = Package(
    name: "SpeechCore",
    platforms: [.macOS(.v26)],
    products: [.library(name: "SpeechCore", targets: ["SpeechCore"])],
    targets: [
        .target(name: "SpeechCore"),
        .testTarget(name: "SpeechCoreTests", dependencies: ["SpeechCore"]),
    ]
)
