// swift-tools-version:6.0
//
// The Qwen3-TTS speech worker. The Rust workspace does not build it: `mise run
// app:bundle` builds it with SwiftPM, because MLX has no Rust binding for this
// model and its Metal shaders need Xcode's Metal Toolchain. `mise run check`
// never builds it, so the CI runner needs no Swift toolchain.
//
// mlx-audio-swift is pinned to one revision: the tested one. To update, change
// the revision, run the real model through `tts-worker`'s test, and note it in
// the pull request. Qwen3-TTS is Apache-2.0; mlx-audio-swift and MLX are MIT.
import PackageDescription

let package = Package(
    name: "qwen-worker",
    platforms: [.macOS(.v14)],
    dependencies: [
        .package(
            url: "https://github.com/Blaizzy/mlx-audio-swift.git",
            revision: "ea001a1087a813abd1d73d7267fb9f807bddb319"
        ),
    ],
    targets: [
        .executableTarget(
            name: "qwen-worker",
            dependencies: [
                .product(name: "MLXAudioTTS", package: "mlx-audio-swift"),
                .product(name: "MLXAudioCore", package: "mlx-audio-swift"),
            ],
            // Swift 5 mode: the model library is not strict-concurrency clean.
            swiftSettings: [.swiftLanguageMode(.v5)]
        ),
    ]
)
