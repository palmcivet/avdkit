// swift-tools-version: 6.0

import PackageDescription

let package = Package(
    name: "Avdkit",
    platforms: [.macOS(.v13)],
    products: [
        .library(name: "Avdkit", targets: ["Avdkit"]),
    ],
    targets: [
        .binaryTarget(
            name: "AvdkitFFI",
            url: "https://github.com/palmcivet/avdkit/releases/download/0.0.3/AvdkitFFI.xcframework.zip",
            checksum: "67d1a164884e61ac2bfc2caf88efa182f79c626a31aa53f14798a65d74e6b759"
        ),
        .target(
            name: "Avdkit",
            dependencies: ["AvdkitFFI"],
            path: "Sources/Avdkit"
        ),
    ]
)
