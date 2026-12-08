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
        .executableTarget(
            name: "SoundZeroApp",
            path: "Sources/SoundZeroApp"
        ),
    ]
)
