use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

use avdfs as _;
use avdkit::{
    environment_prefix, test_avd_prefix, AvdId, BootStatus, CreateDeviceDraft, ErrorCode,
    HardwareConfig, Kit, KitConfig, Operation, OperationResult, PackageKind, ProfileId,
    StartOptions, PRODUCT_NAME,
};
use drivers as _;
use environment as _;
use model as _;
use platform as _;
use process as _;
use serde_json as _;

static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn integration_enabled() -> bool {
    env::var(format!("{}INTEGRATION", environment_prefix())).as_deref() == Ok("1")
}

fn cmdline_integration_enabled() -> bool {
    env::var(format!("{}CMDLINE_INTEGRATION", environment_prefix())).as_deref() == Ok("1")
}

struct IsolatedAndroidHome {
    root: PathBuf,
    id: AvdId,
    sdk_root: PathBuf,
    previous_user_home: Option<String>,
    previous_avd_home: Option<String>,
    previous_sdk_root: Option<String>,
}

impl IsolatedAndroidHome {
    fn install(id: AvdId, sdk_root: PathBuf) -> Self {
        let root = env::temp_dir().join(format!(
            "{}integration_{}",
            test_avd_prefix(),
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("user/avd")).unwrap();
        let previous_user_home = env::var("ANDROID_USER_HOME").ok();
        let cli_root = previous_user_home
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                Path::new(&env::var("HOME").expect("HOME is required")).join(".android")
            })
            .join("cli");
        if cli_root.exists() {
            let status = Command::new("ln")
                .args(["-s"])
                .arg(&cli_root)
                .arg(root.join("user/cli"))
                .status()
                .expect("ln is required for Android CLI state isolation");
            assert!(status.success(), "could not link Android CLI state");
        }
        let previous_avd_home = env::var("ANDROID_AVD_HOME").ok();
        let previous_sdk_root = env::var("ANDROID_SDK_ROOT").ok();
        env::set_var("ANDROID_USER_HOME", root.join("user"));
        env::set_var("ANDROID_AVD_HOME", root.join("user/avd"));
        env::set_var("ANDROID_SDK_ROOT", &sdk_root);
        Self {
            root,
            id,
            sdk_root,
            previous_user_home,
            previous_avd_home,
            previous_sdk_root,
        }
    }

    fn restore(name: &str, value: &Option<String>) {
        match value {
            Some(value) => env::set_var(name, value),
            None => env::remove_var(name),
        }
    }
}

impl Drop for IsolatedAndroidHome {
    fn drop(&mut self) {
        let adb = self.sdk_root.join("platform-tools/adb");
        let mut matching_serials = Vec::new();
        if let Ok(output) = Command::new(&adb).args(["devices"]).output() {
            for serial in String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter_map(|line| line.split_whitespace().next())
                .filter(|serial| serial.starts_with("emulator-"))
            {
                let name = Command::new(&adb)
                    .args(["-s", serial, "shell", "getprop", "ro.boot.qemu.avd_name"])
                    .output()
                    .ok()
                    .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned());
                if name.as_deref() == Some(self.id.as_str()) {
                    matching_serials.push(serial.to_owned());
                    let _ = Command::new(&adb)
                        .args(["-s", serial, "emu", "kill"])
                        .output();
                }
            }
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let visible = Command::new(&adb)
                .args(["devices"])
                .output()
                .ok()
                .is_some_and(|output| {
                    String::from_utf8_lossy(&output.stdout)
                        .lines()
                        .filter_map(|line| line.split_whitespace().next())
                        .any(|serial| matching_serials.iter().any(|value| value == serial))
                });
            if !visible {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        let _ = fs::remove_dir_all(&self.root);
        Self::restore("ANDROID_USER_HOME", &self.previous_user_home);
        Self::restore("ANDROID_AVD_HOME", &self.previous_avd_home);
        Self::restore("ANDROID_SDK_ROOT", &self.previous_sdk_root);
    }
}

async fn finish(operation: Operation) -> Result<OperationResult, Box<avdkit::Error>> {
    while operation.next_event().await.is_some() {}
    operation.result().await.map_err(Box::new)
}

fn sdk_root() -> PathBuf {
    env::var_os("ANDROID_SDK_ROOT")
        .or_else(|| env::var_os("ANDROID_HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(&env::var("HOME").expect("HOME is required")).join("Library/Android/sdk")
        })
}

#[tokio::test]
async fn create_start_stop_delete_lifecycle() {
    if !integration_enabled() {
        return;
    }
    let _env_guard = ENV_LOCK.lock().await;

    let id = AvdId::new(format!(
        "{}integration_{}",
        test_avd_prefix(),
        std::process::id()
    ))
    .unwrap();
    let isolated = IsolatedAndroidHome::install(id.clone(), sdk_root());
    let original_home = env::var("HOME").expect("HOME is required");
    env::set_var("HOME", isolated.root.join("failure-home"));
    let failure_kit = Kit::new_async(KitConfig::default()).await.unwrap();
    env::set_var("HOME", &original_home);
    let report = failure_kit.environment().await.unwrap();
    assert!(report.snapshot.host.supported, "requires macOS arm64");
    let abi = report
        .snapshot
        .host
        .android_abi
        .as_value()
        .expect("host Android ABI is required");
    let image = report
        .snapshot
        .installed_packages
        .iter()
        .find(|package| {
            package.installed
                && package.id.kind == PackageKind::SystemImage
                && package.id.abi.as_deref() == Some(abi)
        })
        .expect("install a host-compatible system image before running integration tests")
        .id
        .clone();
    let profile = ProfileId::new("medium_phone").unwrap();
    assert!(failure_kit
        .profiles()
        .await
        .unwrap()
        .iter()
        .any(|candidate| candidate.id == profile));

    let failure_id = AvdId::new(format!(
        "{}compensation_{}",
        test_avd_prefix(),
        std::process::id()
    ))
    .unwrap();
    fs::create_dir_all(report.snapshot.paths.data_root.parent().unwrap()).unwrap();
    fs::write(&report.snapshot.paths.data_root, "block backup directory").unwrap();
    let failure_plan = failure_kit
        .plan_create(CreateDeviceDraft {
            id: failure_id.clone(),
            profile: profile.clone(),
            image: image.clone(),
            display_name: None,
            hardware: HardwareConfig::default(),
        })
        .unwrap();
    let error = finish(failure_kit.execute_plan(failure_plan))
        .await
        .unwrap_err();
    assert_eq!(error.failed_step.as_deref(), Some("rename"));
    assert_eq!(error.compensations.len(), 1);
    assert!(error.compensations[0].succeeded);
    let avd_root = &report.snapshot.paths.avd_root;
    assert!(!avd_root.join("medium_phone.ini").exists());
    assert!(!avd_root.join("medium_phone.avd").exists());
    assert!(!avd_root.join(format!("{failure_id}.ini")).exists());
    assert!(!avd_root.join(format!("{failure_id}.avd")).exists());
    fs::remove_file(&report.snapshot.paths.data_root).unwrap();

    let kit = Kit::new_async(KitConfig::default()).await.unwrap();

    let plan = kit
        .plan_create(CreateDeviceDraft {
            id: id.clone(),
            profile,
            image,
            display_name: Some("Integration Test Device".into()),
            hardware: HardwareConfig::default(),
        })
        .unwrap();
    assert!(matches!(
        finish(kit.execute_plan(plan)).await.unwrap(),
        OperationResult::PlanCompleted { .. }
    ));
    assert_eq!(kit.get_device(&id).await.unwrap().id, id);
    assert_eq!(kit.boot_status(&id).await.unwrap(), BootStatus::Offline);

    assert!(matches!(
        finish(kit.start(id.clone(), StartOptions::default()))
            .await
            .unwrap(),
        OperationResult::DeviceStarted { .. }
    ));
    assert_eq!(kit.boot_status(&id).await.unwrap(), BootStatus::Ready);
    assert!(matches!(
        finish(kit.start(id.clone(), StartOptions::default()))
            .await
            .unwrap(),
        OperationResult::DeviceStarted { .. }
    ));

    assert_eq!(
        finish(kit.stop(id.clone())).await.unwrap(),
        OperationResult::DeviceStopped { id: id.clone() }
    );
    assert_eq!(kit.boot_status(&id).await.unwrap(), BootStatus::Offline);
    assert_eq!(
        finish(kit.stop(id.clone())).await.unwrap(),
        OperationResult::DeviceStopped { id: id.clone() }
    );

    assert_eq!(
        finish(kit.delete_device(id.clone())).await.unwrap(),
        OperationResult::DeviceDeleted { id: id.clone() }
    );
    assert_eq!(
        kit.get_device(&id).await.unwrap_err().code,
        ErrorCode::DeviceNotFound
    );
    drop(isolated);
}

struct IsolatedCmdlineHome {
    root: PathBuf,
    prev_home: Option<String>,
    prev_user: Option<String>,
    prev_avd: Option<String>,
    prev_java: Option<String>,
}

impl IsolatedCmdlineHome {
    fn install(root: PathBuf, user_home: &Path, custom_avd_home: &Path, java_home: &Path) -> Self {
        let prev_home = env::var("HOME").ok();
        let prev_user = env::var("ANDROID_USER_HOME").ok();
        let prev_avd = env::var("ANDROID_AVD_HOME").ok();
        let prev_java = env::var("JAVA_HOME").ok();
        env::set_var("HOME", root.join("home"));
        env::set_var("ANDROID_USER_HOME", user_home);
        env::set_var("ANDROID_AVD_HOME", custom_avd_home);
        env::set_var("JAVA_HOME", java_home);
        Self {
            root,
            prev_home,
            prev_user,
            prev_avd,
            prev_java,
        }
    }
}

impl Drop for IsolatedCmdlineHome {
    fn drop(&mut self) {
        IsolatedAndroidHome::restore("HOME", &self.prev_home);
        IsolatedAndroidHome::restore("ANDROID_USER_HOME", &self.prev_user);
        IsolatedAndroidHome::restore("ANDROID_AVD_HOME", &self.prev_avd);
        IsolatedAndroidHome::restore("JAVA_HOME", &self.prev_java);
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn cmdline_tools_container_integration() {
    if !cmdline_integration_enabled() {
        return;
    }
    let _env_guard = ENV_LOCK.lock().await;

    let container = env::var(format!("{}TEST_CONTAINER", environment_prefix()))
        .unwrap_or_else(|_| format!("{PRODUCT_NAME}-test-cmdline"));
    let root = env::temp_dir().join(format!(
        "{}cmdline_integration_{}",
        test_avd_prefix(),
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    let sdk_dir = root.join("sdk");
    let java_home = root.join("java");
    let user_home = root.join("user");
    let custom_avd_home = root.join("custom-avd-home");
    fs::create_dir_all(sdk_dir.join("cmdline-tools/23.0/bin")).unwrap();
    fs::create_dir_all(sdk_dir.join("emulator")).unwrap();
    fs::create_dir_all(sdk_dir.join("platform-tools")).unwrap();
    fs::create_dir_all(sdk_dir.join("system-images/android-36/google_apis/arm64-v8a")).unwrap();
    fs::create_dir_all(java_home.join("bin")).unwrap();
    fs::create_dir_all(&user_home).unwrap();
    fs::create_dir_all(&custom_avd_home).unwrap();

    fs::write(
        sdk_dir.join("cmdline-tools/23.0/source.properties"),
        "Pkg.Path=cmdline-tools;23.0\nPkg.Revision=23.0\n",
    )
    .unwrap();
    fs::write(
        sdk_dir.join("emulator/source.properties"),
        "Pkg.Path=emulator\nPkg.Revision=37.1.11\n",
    )
    .unwrap();
    fs::write(
        sdk_dir.join("platform-tools/source.properties"),
        "Pkg.Path=platform-tools\nPkg.Revision=37.0.1\n",
    )
    .unwrap();
    fs::write(
        sdk_dir.join("system-images/android-36/google_apis/arm64-v8a/source.properties"),
        "Pkg.Revision=7\nSystemImage.Abi=arm64-v8a\n",
    )
    .unwrap();

    let write_exec = |path: &Path, script: &str| {
        fs::write(path, script).unwrap();
        let status = Command::new("chmod")
            .args(["+x"])
            .arg(path)
            .status()
            .unwrap();
        assert!(status.success());
    };

    let original_home = env::var("HOME").expect("HOME is required");
    write_exec(
        &java_home.join("bin/java"),
        &format!(
            "#!/bin/sh\nHOME='{}' exec podman exec -i {container} /opt/java/openjdk/bin/java \"$@\"\n",
            original_home
        ),
    );
    write_exec(
        &sdk_dir.join("cmdline-tools/23.0/bin/avdmanager"),
        &format!(
            "#!/bin/sh\nHOME='{}' exec podman exec -i -e ANDROID_HOME=/opt/sdk -e ANDROID_SDK_ROOT=/opt/sdk -e ANDROID_USER_HOME=\"$ANDROID_USER_HOME\" -e ANDROID_AVD_HOME=\"$ANDROID_AVD_HOME\" -e JAVA_HOME=/opt/java/openjdk {container} /opt/sdk/cmdline-tools/23.0/bin/avdmanager \"$@\"\n",
            original_home
        ),
    );
    write_exec(
        &sdk_dir.join("cmdline-tools/23.0/bin/sdkmanager"),
        &format!(
            "#!/bin/sh\nHOME='{}' exec podman exec -i -e ANDROID_HOME=/opt/sdk -e ANDROID_SDK_ROOT=/opt/sdk -e JAVA_HOME=/opt/java/openjdk {container} /opt/sdk/cmdline-tools/20.0/bin/sdkmanager \"$@\"\n",
            original_home
        ),
    );
    write_exec(
        &sdk_dir.join("platform-tools/adb"),
        "#!/bin/sh\necho 'List of devices attached'\necho ''\n",
    );
    write_exec(&sdk_dir.join("emulator/emulator"), "#!/bin/sh\nexit 0\n");

    let isolated = IsolatedCmdlineHome::install(root, &user_home, &custom_avd_home, &java_home);

    let kit = Kit::new_async(KitConfig {
        sdk_root: Some(sdk_dir.clone()),
        ..KitConfig::default()
    })
    .await
    .unwrap();

    let report = kit.environment().await.unwrap();
    assert_eq!(
        report
            .snapshot
            .environment
            .iter()
            .find(|entry| entry.name == "JAVA_HOME")
            .map(|entry| entry.value.as_str()),
        Some(java_home.to_string_lossy().as_ref())
    );
    for id in [
        avdkit::CapabilityId::DevicesProfiles,
        avdkit::CapabilityId::DevicesPlanCreate,
        avdkit::CapabilityId::DevicesDelete,
    ] {
        assert!(matches!(
            &report.capabilities.capability(id).unwrap().state,
            avdkit::CapabilityState::Available { implementation } if implementation == "avdmanager"
        ));
    }

    // 1. Full device catalog with display names via avdmanager
    let profiles = kit.profiles().await.unwrap();
    assert!(profiles.len() > 20);
    let medium_phone = profiles
        .iter()
        .find(|profile| profile.id.as_str() == "medium_phone")
        .unwrap();
    assert_eq!(
        medium_phone.display_name.as_value().map(String::as_str),
        Some("Medium Phone")
    );

    // 2. Direct creation at custom path (-p) in separate ANDROID_AVD_HOME, even when medium_phone exists
    let existing_profile_dir = custom_avd_home.join("medium_phone.avd");
    fs::create_dir_all(&existing_profile_dir).unwrap();
    fs::write(
        custom_avd_home.join("medium_phone.ini"),
        format!(
            "path={}\ntarget=android-36\n",
            existing_profile_dir.display()
        ),
    )
    .unwrap();
    fs::write(
        existing_profile_dir.join("config.ini"),
        "AvdId=medium_phone\n",
    )
    .unwrap();

    let target_id = AvdId::new(format!(
        "{}container_{}",
        test_avd_prefix(),
        std::process::id()
    ))
    .unwrap();
    let image = model::PackageId::parse("system-images;android-36;google_apis;arm64-v8a").unwrap();

    let plan = kit
        .plan_create(CreateDeviceDraft {
            id: target_id.clone(),
            profile: ProfileId::new("medium_phone").unwrap(),
            image: image.clone(),
            display_name: Some("Container Test Device".into()),
            hardware: HardwareConfig {
                ram_mib: Some(4096),
                ..HardwareConfig::default()
            },
        })
        .unwrap();
    assert!(matches!(
        finish(kit.execute_plan(plan)).await.unwrap(),
        OperationResult::PlanCompleted { .. }
    ));

    let created_device = kit.get_device(&target_id).await.unwrap();
    assert_eq!(created_device.id, target_id);
    assert_eq!(
        created_device.display_name.as_value().map(String::as_str),
        Some("Container Test Device")
    );
    assert_eq!(
        created_device.profile.as_value().map(ProfileId::as_str),
        Some("medium_phone")
    );
    assert!(existing_profile_dir.join("config.ini").is_file());

    // 3. Delete created AVD via avdmanager
    assert_eq!(
        finish(kit.delete_device(target_id.clone())).await.unwrap(),
        OperationResult::DeviceDeleted {
            id: target_id.clone()
        }
    );
    assert_eq!(
        kit.get_device(&target_id).await.unwrap_err().code,
        ErrorCode::DeviceNotFound
    );
    drop(isolated);
}
