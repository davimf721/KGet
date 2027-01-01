// swift-tools-version: 5.9
// KGet macOS App Package

import PackageDescription

let package = Package(
    name: "KGet",
    platforms: [
        .macOS(.v13)
    ],
    targets: [
        .executableTarget(
            name: "KGet",
            path: "KGet",
            exclude: [
                "Info.plist",
                "KGet.entitlements"
            ],
            sources: [
                "KGetApp.swift",
                "LinkSecrets.swift",
                "SharedSettings.swift",
                "QueueDownloads.swift",
                "QueueService.swift",
                "Quitting.swift",
                "UrlPattern.swift",
                "DownloadManager.swift",
                "OutputReader.swift",
                "DaemonQueue.swift",
                "UpdateManager.swift",
                "ContentView.swift",
                "MenuBarView.swift",
                "SettingsView.swift",
                "ZipPreview.swift"
            ]
        ),
        // The share extension's link handling, without AppKit, so it can be
        // tested here; build-native-macos.sh compiles the extension itself.
        .target(
            name: "KGetShareLink",
            path: "ShareExtension",
            exclude: [
                "Info.plist",
                "ShareExtension.entitlements",
                "ShareViewController.swift"
            ],
            sources: ["SharedLink.swift"]
        ),
        .testTarget(
            name: "KGetTests",
            dependencies: ["KGet", "KGetShareLink"],
            path: "Tests/KGetTests"
        )
    ]
)
