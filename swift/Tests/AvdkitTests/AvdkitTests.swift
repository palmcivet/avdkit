import Testing
@testable import Avdkit

@Test
func defaultConfigurationQueriesEnvironment() async throws {
    let kit = try Kit(config: defaultKitConfig())
    let report = try await kit.environment()
    #if os(macOS)
    #expect(report.snapshot.host.platform == .macOs)
    #expect(report.snapshot.acceleration.backend == .hvf)
    #expect(report.snapshot.acceleration.available == report.snapshot.acceleration.reasons.isEmpty)
    #elseif os(Linux)
    #expect(report.snapshot.host.platform == .linux)
    #expect(report.snapshot.acceleration.backend == .kvm)
    #expect(report.snapshot.acceleration.available == report.snapshot.acceleration.reasons.isEmpty)
    #else
    #expect(report.snapshot.host.platform == .unsupported)
    #expect(!report.snapshot.acceleration.available)
    #expect(!report.snapshot.acceleration.reasons.isEmpty)
    #endif
    #expect(!report.snapshot.paths.sdkRoot.isEmpty)
    #expect(!report.capabilities.isEmpty)
    #expect(report.capabilities.contains { $0.id == .runtimeLogs })
    _ = try await kit.listCorruptedDevices()
}

@Test
func emulatorLogsValidatesTailLinesAndMissingDevice() async throws {
    let kit = try Kit(config: defaultKitConfig())
    do {
        _ = try await kit.emulatorLogs(id: "avdkit_test_missing_swift_logs", tailLines: 0)
        Issue.record("zero tailLines should fail")
    } catch let error as BindingError {
        if case .InvalidInput = error {
            // expected
        } else {
            Issue.record("expected InvalidInput, got \(error)")
        }
    }

    do {
        _ = try await kit.emulatorLogs(id: "avdkit_test_missing_swift_logs", tailLines: 50)
        Issue.record("missing AVD logs should fail")
    } catch let error as BindingError {
        if case .DeviceNotFound = error {
            // expected
        } else {
            Issue.record("expected DeviceNotFound, got \(error)")
        }
    }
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
