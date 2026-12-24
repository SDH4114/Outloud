// swift-tools-version: 6.2
import PackageDescription

let package = Package(
    name: "Natter",
    platforms: [.macOS(.v26)],
    products: [
        .executable(name: "Natter", targets: ["Natter"]),
        .executable(name: "natter-cli", targets: ["natter-cli"]),
    ],
    dependencies: [
        // Pure logic: no MLX, no UI.
        .package(path: "Core"),
        .package(url: "https://github.com/ml-explore/mlx-swift.git", .upToNextMinor(from: "0.33.0")),
        .package(url: "https://github.com/huggingface/swift-transformers.git", from: "1.4.0"),
        .package(url: "https://github.com/huggingface/swift-huggingface.git", from: "1.0.1"),
    ],
    targets: [
        // Whisper on MLX, media decoding, model downloads.
        .target(
            name: "NatterEngine",
            dependencies: [
                .product(name: "NatterCore", package: "Core"),
                .product(name: "MLX", package: "mlx-swift"),
                .product(name: "MLXNN", package: "mlx-swift"),
                .product(name: "Tokenizers", package: "swift-transformers"),
                .product(name: "HuggingFace", package: "swift-huggingface"),
            ]
        ),
        .executableTarget(
            name: "Natter",
            dependencies: [.product(name: "NatterCore", package: "Core"), "NatterEngine"],
            // TRIAL lets scripts/trial.sh drive the app. A Release build has it only when asked (scripts/app.sh Trial).
            swiftSettings: [.defaultIsolation(MainActor.self), .define("TRIAL", .when(configuration: .debug))]
                + (Context.environment["NATTER_TRIAL_BUILD"] == nil ? [] : [.define("TRIAL")])
        ),
        .executableTarget(name: "natter-cli", dependencies: [.product(name: "NatterCore", package: "Core"), "NatterEngine"]),
        .testTarget(name: "NatterEngineTests", dependencies: [.product(name: "NatterCore", package: "Core"), "NatterEngine"]),
    ]
)
