//! Host-specific paths and platform capabilities.
//!
//! Other crates consume this description instead of branching on the target
//! operating system themselves.

mod process;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use model::{CpuArchitecture, Field, Host, Platform, PlatformPaths};

pub use process::{
    copy_symlink, create_symlink, is_cross_device_error, prepare_child, prepare_detached_child,
    process_executable, process_exists, signal_process_group, ProcessGroup, ProcessSignal,
};

/// Raw outcome of probing host hardware virtualization acceleration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccelerationProbe {
    /// Apple `Hypervisor.framework` (`kern.hv_support` != 0).
    HvfAvailable,
    /// Apple `Hypervisor.framework` is disabled or unsupported by the host/VM.
    HvfUnavailable,
    /// Linux `/dev/kvm` exists and is readable and writable by the current user.
    KvmAvailable,
    /// Linux `/dev/kvm` was not found.
    KvmMissing,
    /// Linux `/dev/kvm` exists, but the current user lacks read/write access.
    KvmPermissionDenied,
    /// Linux `/dev/kvm` could not be opened for another OS reason.
    KvmUnusable(String),
    /// The current operating system has no hypervisor probe implementation.
    UnsupportedPlatform,
}

/// Host-specific defaults consumed by environment discovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Description {
    /// Host identity.
    pub host: Host,
    /// Host hardware virtualization acceleration probe result.
    pub acceleration: AccelerationProbe,
    /// Default or environment-selected paths.
    pub paths: PlatformPaths,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginShell {
    pub program: PathBuf,
    pub args: Vec<String>,
}

pub fn process_environment() -> BTreeMap<String, String> {
    std::env::vars().collect()
}

pub fn login_shell(environment: &BTreeMap<String, String>) -> Option<LoginShell> {
    if current_platform() != Platform::MacOs {
        return None;
    }
    let program = environment
        .get("SHELL")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/bin/zsh"));
    Some(LoginShell {
        program,
        args: vec!["-l".into(), "-c".into(), "env".into()],
    })
}

/// Returns a platform-specific manual shell command to install the Android CLI, when known.
pub fn android_cli_install_command(
    platform: Platform,
    architecture: CpuArchitecture,
) -> Option<&'static str> {
    match (platform, architecture) {
        (Platform::MacOs, _) => Some("brew install --cask android-cli"),
        (Platform::Linux, CpuArchitecture::Arm64) => Some(
            "curl -fsSL https://dl.google.com/android/cli/latest/linux_arm64/install.sh | bash",
        ),
        (Platform::Linux, CpuArchitecture::X86_64) => Some(
            "curl -fsSL https://dl.google.com/android/cli/latest/linux_x86_64/install.sh | bash",
        ),
        _ => None,
    }
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinuxPackageManager {
    Apt,
    Dnf,
    Pacman,
    Apk,
}

/// Returns a platform-specific manual shell command to install a compatible JDK, when known.
pub fn java_install_command(platform: Platform) -> Option<&'static str> {
    match platform {
        Platform::MacOs => Some("brew install --cask temurin"),
        Platform::Linux => linux_host_java_install_command(),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
fn linux_host_java_install_command() -> Option<&'static str> {
    static COMMAND: OnceLock<Option<&'static str>> = OnceLock::new();
    *COMMAND.get_or_init(|| {
        let manager = [
            (
                ["/usr/bin/apt-get", "/bin/apt-get"].as_slice(),
                LinuxPackageManager::Apt,
            ),
            (
                ["/usr/bin/dnf", "/bin/dnf"].as_slice(),
                LinuxPackageManager::Dnf,
            ),
            (["/usr/bin/pacman"].as_slice(), LinuxPackageManager::Pacman),
            (
                ["/sbin/apk", "/usr/sbin/apk", "/bin/apk"].as_slice(),
                LinuxPackageManager::Apk,
            ),
        ]
        .into_iter()
        .find_map(|(paths, kind)| paths.iter().any(|p| Path::new(p).is_file()).then_some(kind))?;
        let is_root = unsafe { libc::geteuid() } == 0;
        Some(linux_java_install_command_for(manager, is_root))
    })
}

#[cfg(not(target_os = "linux"))]
fn linux_host_java_install_command() -> Option<&'static str> {
    Some("sudo apt-get update && sudo apt-get install -y openjdk-17-jdk-headless")
}

#[cfg(any(target_os = "linux", test))]
fn linux_java_install_command_for(manager: LinuxPackageManager, is_root: bool) -> &'static str {
    match (manager, is_root) {
        (LinuxPackageManager::Apt, true) => {
            "apt-get update && apt-get install -y openjdk-17-jdk-headless"
        }
        (LinuxPackageManager::Apt, false) => {
            "sudo apt-get update && sudo apt-get install -y openjdk-17-jdk-headless"
        }
        (LinuxPackageManager::Dnf, true) => "dnf install -y java-17-openjdk-devel",
        (LinuxPackageManager::Dnf, false) => "sudo dnf install -y java-17-openjdk-devel",
        (LinuxPackageManager::Pacman, true) => "pacman -Sy --noconfirm jdk17-openjdk",
        (LinuxPackageManager::Pacman, false) => "sudo pacman -Sy --noconfirm jdk17-openjdk",
        (LinuxPackageManager::Apk, true) => "apk add --no-cache openjdk17-jdk",
        (LinuxPackageManager::Apk, false) => "sudo apk add --no-cache openjdk17-jdk",
    }
}

pub fn describe_with_environment(environment: &BTreeMap<String, String>) -> Description {
    let host = current_host();
    let acceleration = probe_acceleration();
    describe_for_host(host, acceleration, environment)
}

fn describe_for_host(
    host: Host,
    acceleration: AccelerationProbe,
    environment: &BTreeMap<String, String>,
) -> Description {
    let home = environment
        .get("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));

    let sdk_root = default_sdk_root(&host, &home);
    let user_root = environment
        .get("ANDROID_USER_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".android"));
    let avd_root = environment
        .get("ANDROID_AVD_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| user_root.join("avd"));

    Description {
        paths: PlatformPaths {
            sdk_root,
            user_root,
            avd_root,
            runtime_root: runtime_root(&host, &home, environment),
            data_root: default_data_root(&host, &home, environment),
        },
        host,
        acceleration,
    }
}

const fn current_platform() -> Platform {
    if cfg!(target_os = "macos") {
        Platform::MacOs
    } else if cfg!(target_os = "linux") {
        Platform::Linux
    } else {
        Platform::Unsupported
    }
}

fn current_host() -> Host {
    host_for(current_platform(), runtime_architecture())
}

fn host_for(platform: Platform, architecture: CpuArchitecture) -> Host {
    let android_abi = match architecture {
        CpuArchitecture::Arm64 => Field::present("arm64-v8a".into()),
        CpuArchitecture::X86_64 => Field::present("x86_64".into()),
        _ => Field::Unavailable,
    };
    Host {
        supported: matches!(platform, Platform::MacOs | Platform::Linux)
            && matches!(architecture, CpuArchitecture::Arm64),
        platform,
        architecture,
        android_abi,
    }
}

#[cfg(target_os = "macos")]
fn probe_acceleration() -> AccelerationProbe {
    let mut value: libc::c_int = 0;
    let mut size = std::mem::size_of::<libc::c_int>();
    let rc = unsafe {
        libc::sysctlbyname(
            c"kern.hv_support".as_ptr(),
            (&mut value as *mut libc::c_int).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc == 0 && size == std::mem::size_of::<libc::c_int>() && value != 0 {
        AccelerationProbe::HvfAvailable
    } else {
        AccelerationProbe::HvfUnavailable
    }
}

#[cfg(target_os = "linux")]
fn probe_acceleration() -> AccelerationProbe {
    probe_kvm_device(Path::new("/dev/kvm"))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn probe_acceleration() -> AccelerationProbe {
    AccelerationProbe::UnsupportedPlatform
}

#[cfg(any(target_os = "linux", test))]
fn probe_kvm_device(path: &Path) -> AccelerationProbe {
    use std::{fs::OpenOptions, io};

    match OpenOptions::new().read(true).write(true).open(path) {
        Ok(_) => AccelerationProbe::KvmAvailable,
        Err(error) if error.kind() == io::ErrorKind::NotFound => AccelerationProbe::KvmMissing,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            AccelerationProbe::KvmPermissionDenied
        }
        Err(error) => AccelerationProbe::KvmUnusable(error.to_string()),
    }
}

fn runtime_architecture() -> CpuArchitecture {
    static ARCHITECTURE: OnceLock<CpuArchitecture> = OnceLock::new();
    *ARCHITECTURE.get_or_init(|| {
        let detected = uname_machine();
        parse_architecture(detected.as_deref().unwrap_or(std::env::consts::ARCH))
    })
}

#[cfg(unix)]
fn uname_machine() -> Option<String> {
    let mut uts: libc::utsname = unsafe { std::mem::zeroed() };
    if unsafe { libc::uname(&mut uts) } != 0 {
        return None;
    }
    let machine = unsafe { std::ffi::CStr::from_ptr(uts.machine.as_ptr()) };
    Some(machine.to_string_lossy().into_owned())
}

#[cfg(not(unix))]
fn uname_machine() -> Option<String> {
    None
}

fn parse_architecture(architecture: &str) -> CpuArchitecture {
    match architecture.trim().to_ascii_lowercase().as_str() {
        "arm64" | "aarch64" => CpuArchitecture::Arm64,
        "x86_64" | "amd64" => CpuArchitecture::X86_64,
        _ => CpuArchitecture::Other,
    }
}

fn default_sdk_root(host: &Host, home: &Path) -> PathBuf {
    match host.platform {
        Platform::MacOs => home.join("Library/Android/sdk"),
        _ => home.join("Android/Sdk"),
    }
}

fn runtime_root(host: &Host, home: &Path, environment: &BTreeMap<String, String>) -> PathBuf {
    match host.platform {
        Platform::MacOs => home.join("Library/Caches/TemporaryItems/avd/running"),
        Platform::Linux => environment
            .get("XDG_RUNTIME_DIR")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".cache"))
            .join("avd/running"),
        _ => home.join(".cache/avd/running"),
    }
}

fn default_data_root(host: &Host, home: &Path, environment: &BTreeMap<String, String>) -> PathBuf {
    match host.platform {
        Platform::MacOs => home
            .join("Library/Application Support")
            .join(model::PRODUCT_NAME),
        Platform::Linux => environment
            .get("XDG_DATA_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"))
            .join(model::PRODUCT_NAME),
        _ => home.join(".local/share").join(model::PRODUCT_NAME),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        sync::atomic::{AtomicU64, Ordering},
    };

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

    #[test]
    fn host_support_is_restricted_to_macos_and_linux_arm64() {
        assert!(host_for(Platform::MacOs, CpuArchitecture::Arm64).supported);
        assert!(host_for(Platform::Linux, CpuArchitecture::Arm64).supported);
        assert!(!host_for(Platform::MacOs, CpuArchitecture::X86_64).supported);
        assert!(!host_for(Platform::Linux, CpuArchitecture::X86_64).supported);
        assert!(!host_for(Platform::Unsupported, CpuArchitecture::Arm64).supported);

        assert_eq!(parse_architecture("arm64"), CpuArchitecture::Arm64);
        assert_eq!(parse_architecture("aarch64\n"), CpuArchitecture::Arm64);
        assert_eq!(parse_architecture("x86_64"), CpuArchitecture::X86_64);
        assert_eq!(parse_architecture("AMD64"), CpuArchitecture::X86_64);
        assert_eq!(parse_architecture("riscv64"), CpuArchitecture::Other);
    }

    #[test]
    fn linux_paths_follow_xdg_and_fall_back_when_unset_or_empty() {
        let host = host_for(Platform::Linux, CpuArchitecture::Arm64);
        let unset = BTreeMap::from([("HOME".into(), "/home/dev".into())]);
        let desc = describe_for_host(host.clone(), AccelerationProbe::KvmAvailable, &unset);
        assert_eq!(desc.paths.sdk_root, PathBuf::from("/home/dev/Android/Sdk"));
        assert_eq!(
            desc.paths.runtime_root,
            PathBuf::from("/home/dev/.cache/avd/running")
        );
        assert_eq!(
            desc.paths.data_root,
            PathBuf::from(format!("/home/dev/.local/share/{}", model::PRODUCT_NAME))
        );

        let empty_xdg = BTreeMap::from([
            ("HOME".into(), "/home/dev".into()),
            ("XDG_RUNTIME_DIR".into(), String::new()),
            ("XDG_DATA_HOME".into(), String::new()),
        ]);
        let desc_empty =
            describe_for_host(host.clone(), AccelerationProbe::KvmAvailable, &empty_xdg);
        assert_eq!(
            desc_empty.paths.runtime_root,
            PathBuf::from("/home/dev/.cache/avd/running")
        );
        assert_eq!(
            desc_empty.paths.data_root,
            PathBuf::from(format!("/home/dev/.local/share/{}", model::PRODUCT_NAME))
        );

        let custom_xdg = BTreeMap::from([
            ("HOME".into(), "/home/dev".into()),
            ("XDG_RUNTIME_DIR".into(), "/run/user/1000".into()),
            ("XDG_DATA_HOME".into(), "/home/dev/.xdg-data".into()),
        ]);
        let desc_custom = describe_for_host(host, AccelerationProbe::KvmAvailable, &custom_xdg);
        assert_eq!(
            desc_custom.paths.runtime_root,
            PathBuf::from("/run/user/1000/avd/running")
        );
        assert_eq!(
            desc_custom.paths.data_root,
            PathBuf::from(format!("/home/dev/.xdg-data/{}", model::PRODUCT_NAME))
        );
    }

    #[test]
    fn install_commands_cover_macos_and_linux_targets() {
        assert_eq!(
            android_cli_install_command(Platform::MacOs, CpuArchitecture::Arm64),
            Some("brew install --cask android-cli")
        );
        assert_eq!(
            android_cli_install_command(Platform::Linux, CpuArchitecture::Arm64),
            Some(
                "curl -fsSL https://dl.google.com/android/cli/latest/linux_arm64/install.sh | bash"
            )
        );
        assert_eq!(
            android_cli_install_command(Platform::Linux, CpuArchitecture::X86_64),
            Some("curl -fsSL https://dl.google.com/android/cli/latest/linux_x86_64/install.sh | bash")
        );
        assert_eq!(
            android_cli_install_command(Platform::Unsupported, CpuArchitecture::Arm64),
            None
        );

        assert_eq!(
            java_install_command(Platform::MacOs),
            Some("brew install --cask temurin")
        );
        assert_eq!(
            linux_java_install_command_for(LinuxPackageManager::Apt, false),
            "sudo apt-get update && sudo apt-get install -y openjdk-17-jdk-headless"
        );
        assert_eq!(
            linux_java_install_command_for(LinuxPackageManager::Apt, true),
            "apt-get update && apt-get install -y openjdk-17-jdk-headless"
        );
        assert_eq!(
            linux_java_install_command_for(LinuxPackageManager::Dnf, false),
            "sudo dnf install -y java-17-openjdk-devel"
        );
        assert_eq!(
            linux_java_install_command_for(LinuxPackageManager::Pacman, true),
            "pacman -Sy --noconfirm jdk17-openjdk"
        );
        assert_eq!(
            linux_java_install_command_for(LinuxPackageManager::Apk, true),
            "apk add --no-cache openjdk17-jdk"
        );
        assert_eq!(java_install_command(Platform::Unsupported), None);
    }

    #[test]
    fn kvm_device_probe_distinguishes_missing_writable_and_permission_denied() {
        let dir = std::env::temp_dir().join(format!(
            "{}kvm_probe_{}_{}",
            model::test_avd_prefix(),
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();

        let missing = dir.join("missing-kvm");
        assert_eq!(probe_kvm_device(&missing), AccelerationProbe::KvmMissing);

        let fake_kvm = dir.join("kvm");
        fs::write(&fake_kvm, b"").unwrap();
        assert_eq!(probe_kvm_device(&fake_kvm), AccelerationProbe::KvmAvailable);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if unsafe { libc::geteuid() } != 0 {
                fs::set_permissions(&fake_kvm, fs::Permissions::from_mode(0o400)).unwrap();
                assert_eq!(
                    probe_kvm_device(&fake_kvm),
                    AccelerationProbe::KvmPermissionDenied
                );
                fs::set_permissions(&fake_kvm, fs::Permissions::from_mode(0o600)).unwrap();
            }
        }

        fs::remove_dir_all(&dir).unwrap();
    }
}
