//! Environment discovery and SDK metadata inspection.

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Component, Path},
    sync::atomic::{AtomicU64, Ordering},
};

use model::{
    AccelerationBackend, AccelerationStatus, CapabilityId, Error, ErrorCode, Host, Reason,
    ReasonCode, Remedy, PRODUCT_NAME, TOOL_ADB, TOOL_ANDROID, TOOL_AVDMANAGER, TOOL_EMULATOR,
    TOOL_SDKMANAGER,
};

pub mod discovery;

static NEXT_LICENSE_TEMP: AtomicU64 = AtomicU64::new(1);

/// Standard license filename for Android SDK packages.
pub const ANDROID_SDK_LICENSE_ID: &str = "android-sdk-license";

/// Standard SHA-1 hash for `android-sdk-license`.
pub const ANDROID_SDK_LICENSE_HASH: &str = "24333f8a63b6825ea9c5514f83c2829b004d1fee";

/// Quotes a shell token using POSIX single quotes when needed.
pub fn shell_quote(value: &str) -> String {
    if !value.is_empty()
        && value.chars().all(|ch| {
            ch.is_ascii_alphanumeric()
                || matches!(ch, '/' | '.' | '_' | '-' | ':' | '+' | '@' | ';')
        })
    {
        value.to_owned()
    } else {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
}

/// Checks whether the standard `android-sdk-license` hash has been accepted in `sdk_root`.
pub fn android_sdk_license_accepted(sdk_root: &Path) -> bool {
    license_hash_accepted(sdk_root, ANDROID_SDK_LICENSE_ID, ANDROID_SDK_LICENSE_HASH)
}

/// Atomically ensures that `android-sdk-license` contains its standard hash in `sdk_root/licenses`.
pub fn ensure_android_sdk_license_accepted(sdk_root: &Path) -> Result<(), Error> {
    if android_sdk_license_accepted(sdk_root) {
        return Ok(());
    }
    let licenses_dir = sdk_root.join("licenses");
    fs::create_dir_all(&licenses_dir).map_err(|error| {
        Error::new(
            ErrorCode::Internal,
            format!(
                "create SDK licenses directory {}: {error}",
                licenses_dir.display()
            ),
        )
    })?;
    let license_path = licenses_dir.join(ANDROID_SDK_LICENSE_ID);
    let mut hashes: Vec<String> = match fs::read_to_string(&license_path) {
        Ok(existing) => existing
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => {
            return Err(Error::new(
                ErrorCode::Internal,
                format!("read SDK license {}: {error}", license_path.display()),
            ))
        }
    };
    if !hashes
        .iter()
        .any(|hash| hash.eq_ignore_ascii_case(ANDROID_SDK_LICENSE_HASH))
    {
        hashes.push(ANDROID_SDK_LICENSE_HASH.to_owned());
    }
    let mut rendered = hashes.join("\n");
    rendered.push('\n');

    let temp_path = licenses_dir.join(format!(
        ".{PRODUCT_NAME}-license-{}-{}.tmp",
        std::process::id(),
        NEXT_LICENSE_TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    let write_result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)
            .map_err(|error| {
                Error::new(
                    ErrorCode::Internal,
                    format!(
                        "create temporary SDK license {}: {error}",
                        temp_path.display()
                    ),
                )
            })?;
        file.write_all(rendered.as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|error| {
                Error::new(
                    ErrorCode::Internal,
                    format!("write SDK license {}: {error}", temp_path.display()),
                )
            })?;
        fs::rename(&temp_path, &license_path).map_err(|error| {
            Error::new(
                ErrorCode::Internal,
                format!("replace SDK license {}: {error}", license_path.display()),
            )
        })
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    write_result
}

/// Builds a manual remedy for accepting `android-sdk-license` in `sdk_root`.
pub fn android_sdk_license_remedy(sdk_root: &Path) -> Remedy {
    let licenses_dir = sdk_root.join("licenses");
    let license_file = licenses_dir.join(ANDROID_SDK_LICENSE_ID);
    Remedy::manual(
        format!(
            "accept Android SDK license {ANDROID_SDK_LICENSE_ID} in {} or configure policy.license_acceptance = allow",
            license_file.display()
        ),
        Some(format!(
            "mkdir -p {} && printf '%s\\n' {ANDROID_SDK_LICENSE_HASH} >> {}",
            shell_quote(&licenses_dir.to_string_lossy()),
            shell_quote(&license_file.to_string_lossy())
        )),
    )
}

/// Builds a `LibraryOperation` remedy for installing an Android SDK package.
pub fn sdk_package_remedy(
    sdk_root: &Path,
    package_slash: &str,
    description_target: &str,
) -> Remedy {
    Remedy::library_operation(
        format!("install {description_target}"),
        Some(format!(
            "android --sdk={} sdk install {}",
            shell_quote(&sdk_root.to_string_lossy()),
            shell_quote(package_slash)
        )),
        CapabilityId::PackagesInstall,
    )
}

/// Maps a low-level platform hypervisor probe into a structured [`AccelerationStatus`].
pub fn acceleration_status(probe: platform::AccelerationProbe) -> AccelerationStatus {
    match probe {
        platform::AccelerationProbe::HvfAvailable => {
            AccelerationStatus::available(AccelerationBackend::Hvf)
        }
        platform::AccelerationProbe::HvfUnavailable => AccelerationStatus::unavailable(
            Some(AccelerationBackend::Hvf),
            vec![Reason::with_remedies(
                ReasonCode::AccelerationUnavailable,
                "macOS Hypervisor.framework (kern.hv_support) is unavailable",
                vec![Remedy::manual(
                    "run on a Mac or macOS virtual machine with Apple Hypervisor.framework enabled",
                    None,
                )],
            )],
        ),
        platform::AccelerationProbe::KvmAvailable => {
            AccelerationStatus::available(AccelerationBackend::Kvm)
        }
        platform::AccelerationProbe::KvmMissing => AccelerationStatus::unavailable(
            Some(AccelerationBackend::Kvm),
            vec![Reason::with_remedies(
                ReasonCode::AccelerationUnavailable,
                "/dev/kvm was not found; KVM hardware acceleration is unavailable",
                vec![Remedy::manual(
                    "enable hardware virtualization (KVM) on the host, or pass `--device /dev/kvm` when running in a container",
                    None,
                )],
            )],
        ),
        platform::AccelerationProbe::KvmPermissionDenied => AccelerationStatus::unavailable(
            Some(AccelerationBackend::Kvm),
            vec![Reason::with_remedies(
                ReasonCode::AccelerationUnavailable,
                "current user does not have read/write access to /dev/kvm",
                vec![Remedy::manual(
                    "grant the current user read/write access to /dev/kvm (for example by joining the `kvm` group and re-logging in, or passing `--device /dev/kvm` when running in a container)",
                    Some("sudo usermod -aG kvm \"$(id -un)\"".into()),
                )],
            )],
        ),
        platform::AccelerationProbe::KvmUnusable(detail) => AccelerationStatus::unavailable(
            Some(AccelerationBackend::Kvm),
            vec![Reason::with_remedies(
                ReasonCode::AccelerationUnavailable,
                format!("/dev/kvm is not usable ({detail}); KVM hardware acceleration is unavailable"),
                vec![Remedy::manual(
                    "verify that the Linux `kvm` kernel module is loaded and hardware virtualization is enabled on the host",
                    None,
                )],
            )],
        ),
        platform::AccelerationProbe::UnsupportedPlatform => AccelerationStatus::unavailable(
            None,
            vec![Reason::new(
                ReasonCode::PlatformNotSupported,
                "hardware acceleration probing is not supported on this platform",
            )],
        ),
    }
}

/// Builds structured remedies when an emulator process reports hardware acceleration failure at runtime.
pub fn runtime_acceleration_remedies(host: &Host, matched_line: &str) -> Vec<Remedy> {
    match host.platform {
        model::Platform::MacOs => acceleration_status(platform::AccelerationProbe::HvfUnavailable)
            .reasons
            .into_iter()
            .flat_map(|reason| reason.remedies)
            .collect(),
        model::Platform::Linux => {
            let probe = if matched_line.to_ascii_lowercase().contains("permission") {
                platform::AccelerationProbe::KvmPermissionDenied
            } else {
                platform::AccelerationProbe::KvmMissing
            };
            acceleration_status(probe)
                .reasons
                .into_iter()
                .flat_map(|reason| reason.remedies)
                .collect()
        }
        _ => Vec::new(),
    }
}

/// Builds structured remedies for a missing or unready Java runtime required by `cmdline-tools`.
pub fn java_remedies(host: &Host) -> Vec<Remedy> {
    vec![Remedy::manual(
        "install Java 17 or later (for example via Homebrew on macOS or your distribution's package manager on Linux) and ensure JAVA_HOME or `java` is on PATH",
        platform::java_install_command(host.platform).map(str::to_owned),
    )]
}

/// Builds structured remedies for a missing or unready tool.
pub fn tool_remedies(
    name: &str,
    code: ReasonCode,
    host: &Host,
    sdk_root: &Path,
    executable_path: Option<&Path>,
) -> Vec<Remedy> {
    if name == TOOL_ANDROID {
        return match code {
            ReasonCode::ToolNotFound => vec![Remedy::manual(
                "install Android CLI and ensure `android` is on PATH",
                platform::android_cli_install_command(host.platform, host.architecture)
                    .map(str::to_owned),
            )],
            ReasonCode::ToolNotReady => {
                let binary = executable_path.map_or_else(
                    || shell_quote(TOOL_ANDROID),
                    |path| shell_quote(&path.to_string_lossy()),
                );
                vec![Remedy::manual(
                    "run Android CLI once in a terminal to complete first-run setup and accept its Terms of Service",
                    Some(format!("{binary} --version")),
                )]
            }
            _ => Vec::new(),
        };
    }

    let sdk_package = match name {
        TOOL_EMULATOR => Some("emulator"),
        TOOL_ADB => Some("platform-tools"),
        TOOL_SDKMANAGER | TOOL_AVDMANAGER => Some("cmdline-tools/latest"),
        _ => None,
    };

    match (sdk_package, code) {
        (Some(pkg), ReasonCode::ToolNotFound | ReasonCode::ToolNotReady) => {
            vec![sdk_package_remedy(
                sdk_root,
                pkg,
                &format!("the Android SDK `{pkg}` package"),
            )]
        }
        _ => Vec::new(),
    }
}

/// Checks one known license hash without depending on command output or prompts.
///
/// Missing, unreadable, or malformed license files are treated as not accepted.
pub fn license_hash_accepted(sdk_root: &Path, license_id: &str, expected_hash: &str) -> bool {
    if expected_hash.is_empty()
        || Path::new(license_id).components().count() != 1
        || !matches!(
            Path::new(license_id).components().next(),
            Some(Component::Normal(_))
        )
    {
        return false;
    }
    fs::read_to_string(sdk_root.join("licenses").join(license_id))
        .map(|contents| {
            contents
                .lines()
                .map(str::trim)
                .any(|hash| hash.eq_ignore_ascii_case(expected_hash))
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::Platform;
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    static NEXT_TEMP_DIR: AtomicU64 = AtomicU64::new(1);

    fn temp_sdk_root() -> PathBuf {
        std::env::temp_dir().join(format!(
            "{}license_test_{}_{}",
            model::test_avd_prefix(),
            std::process::id(),
            NEXT_TEMP_DIR.fetch_add(1, Ordering::Relaxed)
        ))
    }

    #[test]
    fn accepted_licenses_are_read_from_hash_files() {
        let sdk_root = temp_sdk_root();
        let licenses = sdk_root.join("licenses");
        fs::create_dir_all(&licenses).unwrap();
        fs::write(
            licenses.join("android-sdk-license"),
            "first-hash\r\nEXPECTED-HASH\n",
        )
        .unwrap();

        assert!(license_hash_accepted(
            &sdk_root,
            "android-sdk-license",
            "expected-hash"
        ));
        assert!(!license_hash_accepted(
            &sdk_root,
            "android-sdk-license",
            "missing-hash"
        ));
        assert!(!license_hash_accepted(
            &sdk_root,
            "../android-sdk-license",
            "expected-hash"
        ));
        assert!(!android_sdk_license_accepted(&sdk_root));

        fs::write(
            licenses.join(ANDROID_SDK_LICENSE_ID),
            format!("{ANDROID_SDK_LICENSE_HASH}\n"),
        )
        .unwrap();
        assert!(android_sdk_license_accepted(&sdk_root));

        fs::remove_dir_all(sdk_root).unwrap();
    }

    #[test]
    fn missing_license_files_are_not_accepted() {
        assert!(!license_hash_accepted(
            &temp_sdk_root(),
            "android-sdk-license",
            "expected-hash"
        ));
    }

    #[test]
    fn license_writer_is_atomic_clean_and_shell_quotes_paths_and_platforms() {
        let sdk_root = temp_sdk_root();
        ensure_android_sdk_license_accepted(&sdk_root).unwrap();
        let written = fs::read_to_string(sdk_root.join("licenses/android-sdk-license")).unwrap();
        assert_eq!(written, format!("{ANDROID_SDK_LICENSE_HASH}\n"));
        ensure_android_sdk_license_accepted(&sdk_root).unwrap();
        assert_eq!(
            fs::read_to_string(sdk_root.join("licenses/android-sdk-license")).unwrap(),
            written
        );
        fs::remove_dir_all(sdk_root).unwrap();

        let spaced_sdk = Path::new("/Volumes/Work SSD/it's sdk");
        let remedy =
            sdk_package_remedy(spaced_sdk, "emulator", "the Android SDK `emulator` package");
        assert_eq!(
            remedy.command.as_deref(),
            Some("android --sdk='/Volumes/Work SSD/it'\\''s sdk' sdk install emulator")
        );

        let macos_host = Host {
            platform: Platform::MacOs,
            architecture: model::CpuArchitecture::Arm64,
            android_abi: model::Field::present("arm64-v8a".into()),
            supported: true,
        };
        let macos = tool_remedies(
            TOOL_ANDROID,
            ReasonCode::ToolNotFound,
            &macos_host,
            Path::new("/sdk"),
            None,
        );
        assert_eq!(
            macos[0].command.as_deref(),
            Some("brew install --cask android-cli")
        );

        let linux_host = Host {
            platform: Platform::Linux,
            architecture: model::CpuArchitecture::Arm64,
            android_abi: model::Field::present("arm64-v8a".into()),
            supported: true,
        };
        let linux = tool_remedies(
            TOOL_ANDROID,
            ReasonCode::ToolNotFound,
            &linux_host,
            Path::new("/sdk"),
            None,
        );
        assert_eq!(
            linux[0].command.as_deref(),
            Some(
                "curl -fsSL https://dl.google.com/android/cli/latest/linux_arm64/install.sh | bash"
            )
        );
        let linux_java = java_remedies(&linux_host);
        assert!(linux_java[0].message.contains("Java 17"));
        assert_eq!(
            linux_java[0].command.as_deref(),
            platform::java_install_command(Platform::Linux)
        );

        let kvm_denied = acceleration_status(platform::AccelerationProbe::KvmPermissionDenied);
        assert!(!kvm_denied.available);
        assert_eq!(kvm_denied.backend, Some(AccelerationBackend::Kvm));
        assert_eq!(
            kvm_denied.reasons[0].code,
            ReasonCode::AccelerationUnavailable
        );
        assert_eq!(
            kvm_denied.reasons[0].remedies[0].command.as_deref(),
            Some("sudo usermod -aG kvm \"$(id -un)\"")
        );
    }
}
