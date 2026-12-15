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
    targets: [
        .systemLibrary(
            name: "CSoundZeroFFI",
            path: "Sources/CSoundZeroFFI"
        ),
        .executableTarget(
            name: "SoundZeroApp",
            dependencies: ["CSoundZeroFFI"],
            path: "Sources/SoundZeroApp",
            linkerSettings: [
                .unsafeFlags(["-L../target/release", "-lsz_ffi"]),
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
