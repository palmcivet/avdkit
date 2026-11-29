import Testing
@testable import Avdkit

@Test
func defaultConfigurationQueriesEnvironment() async throws {
    let kit = try Kit(config: defaultKitConfig())
    let report = try await kit.environment()
    #if os(macOS)
    #expect(report.snapshot.host.platform == .macOs)
    #elseif os(Linux)
    #expect(report.snapshot.host.platform == .linux)
    #else
    #expect(report.snapshot.host.platform == .unsupported)
    #endif
    #expect(!report.snapshot.paths.sdkRoot.isEmpty)
    #expect(!report.capabilities.isEmpty)
}

@Test
func rejectedOperationHasNoEventsAndAFinalError() async throws {
    let kit = try Kit(config: defaultKitConfig())
    let package = PackageId(
        kind: .systemImage,
        api: nil,
        tag: "google_apis",
        abi: "arm64-v8a",
        qualifier: nil
    )
    let operation = await kit.install(package: package)
    var events: [Event] = []
    for try await event in operation.events {
        events.append(event)
    }
    #expect(events.isEmpty)
    do {
        _ = try await operation.value()
        Issue.record("invalid package installation should fail")
    } catch {
        // The generated BindingError is the expected final value.
    }
}
