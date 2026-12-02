use avdkit_model::{
    AccelerationBackend, AccelerationStatus, AvdId, Capability, CapabilityId, CapabilityMatrix,
    CapabilityState, Compensation, Diagnostic, Error, ErrorCode, Field, HardwareConfig,
    OperationResult, PackageId, PackageKind, Plan, PlanIntent, PlanKind, PlanStep, PlanStepKind,
    Platform, ProfileId, Reason, ReasonCode, Remedy, Snapshot, SnapshotId, StartOptions,
};
use serde::Serialize;
use thiserror as _;

fn assert_golden<T: Serialize>(value: &T, expected: &str) {
    let actual = format!("{}\n", serde_json::to_string_pretty(value).unwrap());
    assert_eq!(actual, expected);
}

#[test]
fn capability_matrix_matches_golden_contract() {
    let matrix = CapabilityMatrix {
        capabilities: vec![
            Capability {
                id: CapabilityId::Environment,
                state: CapabilityState::Available {
                    implementation: "platform_probe".into(),
                },
            },
            Capability {
                id: CapabilityId::RuntimeStart,
                state: CapabilityState::Unavailable {
                    reasons: vec![Reason::not_implemented()],
                },
            },
        ],
    };

    assert_golden(&matrix, include_str!("golden/capability-matrix.json"));
}

#[test]
fn plan_matches_golden_contract() {
    let plan = Plan {
        id: "create:phone_one".into(),
        kind: PlanKind::CreateDevice,
        intent: PlanIntent::CreateDevice {
            draft: avdkit_model::CreateDeviceDraft {
                id: avdkit_model::AvdId::new("phone_one").unwrap(),
                profile: ProfileId::new("medium_phone").unwrap(),
                image: PackageId {
                    kind: PackageKind::SystemImage,
                    api: Some("36".into()),
                    tag: Some("google_apis".into()),
                    abi: Some("arm64-v8a".into()),
                    qualifier: None,
                },
                display_name: Some("Phone One".into()),
                hardware: HardwareConfig::default(),
            },
        },
        steps: vec![
            PlanStep {
                id: "create".into(),
                kind: PlanStepKind::ToolCall,
                description: "create an AVD from profile medium_phone".into(),
                compensation: Some(Compensation {
                    description: "remove the newly created AVD".into(),
                }),
            },
            PlanStep {
                id: "rename".into(),
                kind: PlanStepKind::FileRewrite,
                description: "move the AVD to phone_one".into(),
                compensation: None,
            },
            PlanStep {
                id: "image".into(),
                kind: PlanStepKind::FileRewrite,
                description: "point the AVD at system-images;android-36;google_apis;arm64-v8a"
                    .into(),
                compensation: None,
            },
            PlanStep {
                id: "display_name".into(),
                kind: PlanStepKind::FileRewrite,
                description: "set display name to Phone One".into(),
                compensation: None,
            },
        ],
    };

    assert_golden(&plan, include_str!("golden/plan.json"));
}

#[test]
fn error_matches_golden_contract() {
    let mut error = Error::new(
        ErrorCode::ToolOutputUnrecognized,
        "version output is invalid",
    );
    error.failed_step = Some("read_version".into());
    error.diagnostic = Some(Box::new(Diagnostic {
        command: Some("android --version".into()),
        stdout: Some("unknown\n".into()),
        stderr: Some(String::new()),
        exit_status: Some(0),
    }));

    assert_golden(&error, include_str!("golden/error.json"));
}

#[test]
fn snapshot_models_and_results_match_json_contract() {
    let snapshot = Snapshot {
        id: SnapshotId::new("ci_ready").unwrap(),
        size_bytes: Field::present(1048576),
    };
    assert_eq!(
        serde_json::to_value(&snapshot).unwrap(),
        serde_json::json!({
            "id": "ci_ready",
            "size_bytes": {
                "state": "present",
                "value": 1048576
            }
        })
    );

    let start_options = StartOptions {
        no_snapshot_save: true,
        snapshot: Some(SnapshotId::new("ci_ready").unwrap()),
        ..StartOptions::default()
    };
    assert_eq!(
        serde_json::to_value(&start_options).unwrap(),
        serde_json::json!({
            "cold": false,
            "no_snapshot_save": true,
            "snapshot": "ci_ready",
            "wipe_data": false,
            "headless": false,
            "multi_instance": false
        })
    );

    let saved = OperationResult::SnapshotSaved {
        id: AvdId::new("phone_one").unwrap(),
        snapshot: SnapshotId::new("ci_ready").unwrap(),
    };
    assert_eq!(
        serde_json::to_value(&saved).unwrap(),
        serde_json::json!({
            "kind": "snapshot_saved",
            "id": "phone_one",
            "snapshot": "ci_ready"
        })
    );

    let reason = Reason::with_remedies(
        avdkit_model::ReasonCode::ToolNotFound,
        "emulator was not found",
        vec![avdkit_model::Remedy::library_operation(
            "install the Android SDK `emulator` package",
            Some("android --sdk=/sdk sdk install emulator".into()),
            CapabilityId::PackagesInstall,
        )],
    );
    assert_eq!(
        serde_json::to_value(&reason).unwrap(),
        serde_json::json!({
            "code": "tool_not_found",
            "message": "emulator was not found",
            "remedies": [
                {
                    "message": "install the Android SDK `emulator` package",
                    "command": "android --sdk=/sdk sdk install emulator",
                    "kind": "library_operation",
                    "operation": "packages_install"
                }
            ]
        })
    );
}

#[test]
fn host_platform_matches_json_contract() {
    assert_eq!(serde_json::to_value(Platform::MacOs).unwrap(), "mac_os");
    assert_eq!(serde_json::to_value(Platform::Linux).unwrap(), "linux");
    assert_eq!(
        serde_json::to_value(Platform::Unsupported).unwrap(),
        "unsupported"
    );
    assert!(serde_json::from_str::<Platform>("\"windows\"").is_err());

    let accel_available = AccelerationStatus::available(AccelerationBackend::Hvf);
    assert!(accel_available.unmet_reasons().is_empty());
    assert_eq!(
        serde_json::to_value(&accel_available).unwrap(),
        serde_json::json!({
            "backend": "hvf",
            "available": true,
            "reasons": []
        })
    );
    let accel_empty_unavailable =
        AccelerationStatus::unavailable(Some(AccelerationBackend::Hvf), Vec::new());
    assert_eq!(accel_empty_unavailable.reasons.len(), 1);
    assert_eq!(
        accel_empty_unavailable.reasons[0].code,
        ReasonCode::AccelerationUnavailable
    );
    assert_eq!(
        accel_empty_unavailable.unmet_reasons(),
        accel_empty_unavailable.reasons
    );

    let accel_unavailable = AccelerationStatus::unavailable(
        Some(AccelerationBackend::Kvm),
        vec![Reason::with_remedies(
            ReasonCode::AccelerationUnavailable,
            "current user does not have read/write access to /dev/kvm",
            vec![Remedy::manual(
                "grant the current user read/write access to /dev/kvm",
                Some("sudo usermod -aG kvm \"$(id -un)\"".into()),
            )],
        )],
    );
    assert_eq!(
        serde_json::to_value(&accel_unavailable).unwrap(),
        serde_json::json!({
            "backend": "kvm",
            "available": false,
            "reasons": [
                {
                    "code": "acceleration_unavailable",
                    "message": "current user does not have read/write access to /dev/kvm",
                    "remedies": [
                        {
                            "message": "grant the current user read/write access to /dev/kvm",
                            "command": "sudo usermod -aG kvm \"$(id -un)\"",
                            "kind": "manual",
                            "operation": null
                        }
                    ]
                }
            ]
        })
    );
}

#[test]
fn device_profile_corrupted_and_logs_models_match_json_contract() {
    use avdkit_model::{
        CorruptedDevice, CorruptedDeviceCode, DefaultBootMode, Device, EmulatorLogs, FormFactor,
        GpuMode, Profile, ScreenOrientation,
    };

    let device = Device {
        id: AvdId::new("phone_one").unwrap(),
        ini_path: "/user/avd/phone_one.ini".into(),
        avd_path: "/user/avd/phone_one.avd".into(),
        display_name: Field::present("Pixel 9".into()),
        profile: Field::present(ProfileId::new("pixel_9").unwrap()),
        image: Field::present(
            PackageId::parse("system-images/android-36/google_apis/arm64-v8a").unwrap(),
        ),
        target: Field::present("android-36".into()),
        hardware: HardwareConfig {
            ram_mib: Some(4096),
            cpu_count: Some(6),
            screen_width: Some(1080),
            screen_height: Some(2424),
            screen_density: Some(420),
            orientation: Some(ScreenOrientation::Portrait),
            storage_mib: Some(6144),
            sdcard_mib: Some(512),
            vm_heap_mib: Some(512),
            gpu_mode: Some(GpuMode::Host),
            device_frame: Some(true),
        },
        default_boot: Field::present(DefaultBootMode::Quick),
        size_bytes: Field::present(943718400),
    };
    let device_json = serde_json::to_value(&device).unwrap();
    assert_eq!(device_json["ini_path"], "/user/avd/phone_one.ini");
    assert_eq!(device_json["avd_path"], "/user/avd/phone_one.avd");
    assert_eq!(device_json["hardware"]["ram_mib"], 4096);
    assert_eq!(device_json["hardware"]["gpu_mode"], "host");
    assert_eq!(
        device_json["default_boot"],
        serde_json::json!({ "state": "present", "value": "quick" })
    );
    assert_eq!(
        device_json["size_bytes"],
        serde_json::json!({ "state": "present", "value": 943718400_u64 })
    );
    let round_trip: Device = serde_json::from_value(device_json).unwrap();
    assert_eq!(round_trip, device);

    let profile = Profile {
        id: ProfileId::new("wearos_large_round").unwrap(),
        display_name: Field::present("Wear OS Large Round".into()),
        oem: Field::present("Google".into()),
        tag: Field::present("android-wear".into()),
        form_factor: Field::present(FormFactor::Wear),
    };
    assert!(profile.has_form_factor(FormFactor::Wear));
    assert!(!profile.has_form_factor(FormFactor::Phone));
    assert_eq!(
        serde_json::to_value(&profile).unwrap(),
        serde_json::json!({
            "id": "wearos_large_round",
            "display_name": { "state": "present", "value": "Wear OS Large Round" },
            "oem": { "state": "present", "value": "Google" },
            "tag": { "state": "present", "value": "android-wear" },
            "form_factor": { "state": "present", "value": "wear" }
        })
    );

    assert_eq!(
        FormFactor::classify_catalog_entry("pixel_9_pro_fold", Some("Pixel 9 Pro Fold"), None),
        Some(FormFactor::Foldable)
    );
    assert_eq!(
        FormFactor::classify_catalog_entry("Nexus 7", Some("Nexus 7"), None),
        Some(FormFactor::Tablet)
    );
    assert_eq!(
        FormFactor::classify_catalog_entry(
            "tv_1080p",
            Some("Television (1080p)"),
            Some("android-tv")
        ),
        Some(FormFactor::Tv)
    );
    assert_eq!(
        FormFactor::classify_catalog_entry("future_iot", Some("IoT Node"), Some("android-iot")),
        None
    );

    let corrupted = CorruptedDevice {
        id: AvdId::new("broken_one").unwrap(),
        ini_path: "/user/avd/broken_one.ini".into(),
        avd_path: Field::Unavailable,
        code: CorruptedDeviceCode::MissingPath,
        message: "AVD index has no path".into(),
    };
    assert_eq!(
        serde_json::to_value(&corrupted).unwrap(),
        serde_json::json!({
            "id": "broken_one",
            "ini_path": "/user/avd/broken_one.ini",
            "avd_path": { "state": "unavailable" },
            "code": "missing_path",
            "message": "AVD index has no path"
        })
    );

    let logs = EmulatorLogs {
        id: AvdId::new("phone_one").unwrap(),
        stdout_path: Field::present("/data/logs/phone_one/stdout.log".into()),
        stderr_path: Field::Unavailable,
        stdout_tail: Field::present("booting\nready".into()),
        stderr_tail: Field::Unavailable,
    };
    assert_eq!(
        serde_json::to_value(&logs).unwrap()["stdout_tail"],
        serde_json::json!({ "state": "present", "value": "booting\nready" })
    );
    assert_eq!(CapabilityId::RuntimeLogs.as_str(), "runtime_logs");
    assert_eq!(ReasonCode::StaleLock.as_str(), "stale_lock");
    assert_eq!(
        ReasonCode::GpuInitializationFailed.as_str(),
        "gpu_initialization_failed"
    );
    assert_eq!(ReasonCode::InvalidArguments.as_str(), "invalid_arguments");
    assert_eq!(
        ReasonCode::InsufficientDiskSpace.as_str(),
        "insufficient_disk_space"
    );
}
