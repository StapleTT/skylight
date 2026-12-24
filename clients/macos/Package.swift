// swift-tools-version: 5.10
import PackageDescription

let package = Package(
  name: "Skylight",
  platforms: [.macOS("26.0")],
  targets: [
    .target(name: "SkylightCore"),
    .executableTarget(name: "Skylight", dependencies: ["SkylightCore"]),
    .testTarget(name: "SkylightCoreTests", dependencies: ["SkylightCore"]),
  ]
)
