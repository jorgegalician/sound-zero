// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "SoundZeroApp",
    platforms: [
        .macOS(.v15),
    ],
    products: [
        .executable(name: "SoundZero", targets: ["SoundZeroApp"]),
    ],
    dependencies: [
        // In-app updates (D48). tools/release uses the signing tools from the same download.
        .package(url: "https://github.com/sparkle-project/Sparkle", exact: "2.11.0"),
    ],
    targets: [
        .systemLibrary(
            name: "CSoundZeroFFI",
            path: "Sources/CSoundZeroFFI"
        ),
        .executableTarget(
            name: "SoundZeroApp",
            dependencies: ["CSoundZeroFFI", .product(name: "Sparkle", package: "Sparkle")],
            path: "Sources/SoundZeroApp",
            linkerSettings: [
                .unsafeFlags(["-L../target/release", "-lsz_ffi"]),
                .unsafeFlags(["-Xlinker", "-rpath", "-Xlinker", "@executable_path/../Frameworks"]),
                .linkedLibrary("c++"),
                .linkedFramework("AppKit"),
                .linkedFramework("AudioToolbox"),
                .linkedFramework("CoreAudio"),
                .linkedFramework("CoreAudioKit"),
                .linkedFramework("CoreFoundation"),
                .linkedFramework("IOBluetooth"),
                .linkedFramework("Security"),
            ]
        ),
    ]
)
