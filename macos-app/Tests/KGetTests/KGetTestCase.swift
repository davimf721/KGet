import XCTest

/// Every test class starts from this one. A kget that a test starts inherits
/// the environment, so it can never write to the real history.db or
/// config.json, use the keychain, talk to the real daemon, open another app,
/// or put the Mac to sleep.
class KGetTestCase: XCTestCase {
    override class func setUp() {
        super.setUp()
        setenv("KGET_TEST", "1", 1)
        setenv("KGET_KEYCHAIN", "off", 1)
        unsetenv("KGET_RUNTIME_DIR")
        // Some classes give each test a folder of its own.
        setenv("KGET_CONFIG_DIR", FileManager.default.temporaryDirectory
            .appendingPathComponent("kget-tests-\(UUID().uuidString)").path, 1)
    }
}
