use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{
    field::Field,
    ids::{AvdId, PackageId, ProfileId, Revision, Serial, SnapshotId},
};

/// Configuration metadata for one Android virtual device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    /// Stable AVD identifier.
    pub id: AvdId,
    /// Path to the `<id>.ini` index file under the AVD root.
    pub ini_path: PathBuf,
    /// Path to the `.avd` data directory referenced by the index file.
    pub avd_path: PathBuf,
    /// User-facing display name.
    pub display_name: Field<String>,
    /// Hardware profile used by the AVD.
    pub profile: Field<ProfileId>,
    /// System image selected by the AVD.
    pub image: Field<PackageId>,
    /// Android target recorded by the AVD.
    pub target: Field<String>,
    /// Configured guest hardware values parsed from `config.ini`.
    #[serde(default)]
    pub hardware: HardwareConfig,
    /// Default startup mode configured in `config.ini`.
    pub default_boot: Field<DefaultBootMode>,
    /// Total disk size of the `.avd` directory in bytes.
    pub size_bytes: Field<u64>,
}

/// Category of an isolated corrupted AVD entry under the AVD root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CorruptedDeviceCode {
    /// The `.ini` index entry is not a readable UTF-8 regular file.
    InvalidIndex,
    /// The `.ini` index file defines neither `path` nor `path.rel`.
    MissingPath,
    /// The `.avd` data directory pointed to by the index does not exist or is not a directory.
    MissingDirectory,
    /// The `config.ini` entry inside the `.avd` directory exists in an unreadable state.
    UnreadableConfig,
}

impl CorruptedDeviceCode {
    /// Returns the stable snake-case code.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidIndex => "invalid_index",
            Self::MissingPath => "missing_path",
            Self::MissingDirectory => "missing_directory",
            Self::UnreadableConfig => "unreadable_config",
        }
    }
}

/// An AVD index entry whose metadata is corrupted and isolated from healthy device listings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorruptedDevice {
    /// Validated AVD identifier derived from the `.ini` filename.
    pub id: AvdId,
    /// Path to the `<id>.ini` index file.
    pub ini_path: PathBuf,
    /// Resolved `.avd` directory path, when present in the index file.
    pub avd_path: Field<PathBuf>,
    /// Stable corruption category.
    pub code: CorruptedDeviceCode,
    /// Human-readable description of the corruption.
    pub message: String,
}

/// High-level physical form factor of a device hardware profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FormFactor {
    /// Smartphone or handheld device.
    Phone,
    /// Tablet or large-screen slate.
    Tablet,
    /// Foldable or multi-posture handheld device.
    Foldable,
    /// Television (`android-tv`, `google-tv`).
    Tv,
    /// Smartwatch / Wear OS device (`android-wear`).
    Wear,
    /// In-vehicle infotainment system (`android-automotive*`).
    Automotive,
    /// Desktop or Chromebook (`android-desktop`, `chromeos`).
    Desktop,
    /// Extended reality headset or smart glasses (`android-xr`, `ai-glasses`).
    Xr,
}

impl FormFactor {
    /// Returns the stable snake-case identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Phone => "phone",
            Self::Tablet => "tablet",
            Self::Foldable => "foldable",
            Self::Tv => "tv",
            Self::Wear => "wear",
            Self::Automotive => "automotive",
            Self::Desktop => "desktop",
            Self::Xr => "xr",
        }
    }

    /// Classifies a form factor from an `avdmanager` system-image `Tag` value.
    pub fn from_tag(tag: &str) -> Option<Self> {
        let lower = tag.trim().to_ascii_lowercase();
        if lower == "android-tv"
            || lower.starts_with("android-tv-")
            || lower == "google-tv"
            || lower.starts_with("google-tv-")
        {
            Some(Self::Tv)
        } else if lower == "android-wear" || lower.starts_with("android-wear-") || lower == "wear" {
            Some(Self::Wear)
        } else if lower == "android-automotive" || lower.starts_with("android-automotive-") {
            Some(Self::Automotive)
        } else if lower == "android-desktop"
            || lower.starts_with("android-desktop-")
            || lower == "chromeos"
        {
            Some(Self::Desktop)
        } else if lower == "android-xr"
            || lower.starts_with("android-xr-")
            || lower == "ai-glasses"
            || lower.starts_with("ai-glasses-")
        {
            Some(Self::Xr)
        } else {
            None
        }
    }

    /// Infers a form factor from a profile identifier alone (such as Android CLI preset IDs).
    pub fn from_profile_id(id: &str) -> Option<Self> {
        let lower = id.trim().to_ascii_lowercase();
        if lower.contains("fold") || lower.contains("rollable") || lower == "resizable" {
            Some(Self::Foldable)
        } else if lower.contains("tablet")
            || lower.contains("freeform")
            || matches!(
                lower.as_str(),
                "pixel_c" | "nexus 7" | "nexus 7 2013" | "nexus 9" | "nexus 10" | "xoom"
            )
        {
            Some(Self::Tablet)
        } else if lower.contains("desktop") {
            Some(Self::Desktop)
        } else if lower.contains("automotive") {
            Some(Self::Automotive)
        } else if lower.contains("wearos") || lower.starts_with("wear_") || lower.ends_with("_wear")
        {
            Some(Self::Wear)
        } else if lower == "tv" || lower.starts_with("tv_") || lower.ends_with("_tv") {
            Some(Self::Tv)
        } else if lower == "xr"
            || lower.starts_with("xr_")
            || lower.contains("_xr")
            || lower.contains("glasses")
        {
            Some(Self::Xr)
        } else if lower.contains("phone") {
            Some(Self::Phone)
        } else {
            None
        }
    }

    /// Classifies a full `avdmanager` device definition from its `id`, `Name`, and optional `Tag`.
    pub fn classify_catalog_entry(
        id: &str,
        display_name: Option<&str>,
        tag: Option<&str>,
    ) -> Option<Self> {
        if let Some(tag) = tag.map(str::trim).filter(|tag| !tag.is_empty()) {
            return Self::from_tag(tag);
        }
        if let Some(by_id) = Self::from_profile_id(id) {
            return Some(by_id);
        }
        let name_lower = display_name.unwrap_or_default().trim().to_ascii_lowercase();
        if name_lower.contains("fold") || name_lower.contains("rollable") {
            Some(Self::Foldable)
        } else if name_lower.contains("tablet") || name_lower.contains("freeform") {
            Some(Self::Tablet)
        } else if name_lower.contains("automotive") {
            Some(Self::Automotive)
        } else if name_lower.contains("wear os") {
            Some(Self::Wear)
        } else if name_lower.contains("desktop") {
            Some(Self::Desktop)
        } else if name_lower.contains("television")
            || name_lower.contains("android tv")
            || name_lower.contains("google tv")
        {
            Some(Self::Tv)
        } else if name_lower.contains("glasses") || name_lower.contains("headset") {
            Some(Self::Xr)
        } else {
            Some(Self::Phone)
        }
    }
}

/// A device profile offered by an Android tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    /// Stable profile identifier.
    pub id: ProfileId,
    /// User-facing profile name, when supplied by the tool.
    pub display_name: Field<String>,
    /// Device manufacturer (`OEM`), when supplied by the tool.
    pub oem: Field<String>,
    /// System-image tag constraint (`Tag`), when applicable and supplied by the tool.
    pub tag: Field<String>,
    /// Physical form factor of the profile.
    pub form_factor: Field<FormFactor>,
}

impl Profile {
    /// Returns whether this profile matches `expected` form factor.
    pub fn has_form_factor(&self, expected: FormFactor) -> bool {
        self.form_factor.as_value() == Some(&expected)
    }
}

/// Captured emulator process log locations and bounded trailing output for an AVD.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmulatorLogs {
    /// Target AVD identifier.
    pub id: AvdId,
    /// Path to the captured standard output log file, when present on disk.
    pub stdout_path: Field<PathBuf>,
    /// Path to the captured standard error log file, when present on disk.
    pub stderr_path: Field<PathBuf>,
    /// Bounded trailing lines from standard output, when present on disk.
    pub stdout_tail: Field<String>,
    /// Bounded trailing lines from standard error, when present on disk.
    pub stderr_tail: Field<String>,
}

/// A discovered running emulator process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningInstance {
    /// Configured AVD identifier.
    pub id: AvdId,
    /// adb serial associated with the emulator.
    pub serial: Field<Serial>,
    /// Emulator process identifier.
    pub pid: Field<u32>,
}

/// High-level boot state of an emulator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum BootStatus {
    /// No reachable instance is running.
    Offline,
    /// The instance is running but Android is not ready.
    Booting,
    /// Android has completed the required readiness checks.
    Ready,
    /// The instance stopped making boot progress.
    Stuck,
}

/// An Android SDK package and its installation state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    /// Stable package identifier.
    pub id: PackageId,
    /// Installed or advertised package revision.
    pub revision: Field<Revision>,
    /// Whether the package is installed in the selected SDK.
    pub installed: bool,
}

/// Filter criteria for querying available SDK packages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PackageFilter {
    /// Restrict results to a specific package category.
    pub kind: Option<crate::ids::PackageKind>,
    /// Restrict results to a specific API level (with or without `android-` prefix).
    pub api: Option<String>,
    /// Restrict packages to a specific tag (such as `google_apis` or `google_apis_playstore`).
    pub tag: Option<String>,
    /// Restrict system images to a specific guest ABI (such as `arm64-v8a` or `x86_64`).
    pub abi: Option<String>,
    /// Include system images for every guest ABI instead of defaulting to the host ABI.
    pub all_abis: bool,
}

impl PackageFilter {
    /// Checks whether a package identifier satisfies this filter.
    ///
    /// When `abi` is `None` and `all_abis` is `false`, system images are restricted to
    /// `host_abi` when known.
    pub fn matches(&self, id: &PackageId, host_abi: Option<&str>) -> bool {
        if let Some(kind) = self.kind {
            if id.kind != kind {
                return false;
            }
        }
        if let Some(expected_api) = &self.api {
            let expected = expected_api
                .strip_prefix("android-")
                .unwrap_or(expected_api);
            let actual = id
                .api
                .as_deref()
                .map(|api| api.strip_prefix("android-").unwrap_or(api));
            if actual != Some(expected) {
                return false;
            }
        }
        if let Some(expected_tag) = &self.tag {
            if id.tag.as_deref() != Some(expected_tag.as_str()) {
                return false;
            }
        }
        if let Some(expected_abi) = &self.abi {
            if id.abi.as_deref() != Some(expected_abi.as_str()) {
                return false;
            }
        } else if !self.all_abis && id.kind == crate::ids::PackageKind::SystemImage {
            if let Some(host_abi) = host_abi {
                if id.abi.as_deref() != Some(host_abi) {
                    return false;
                }
            }
        }
        true
    }
}

/// Optional hardware overrides for a device-creation or device-edit request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct HardwareConfig {
    /// Guest RAM in mebibytes.
    pub ram_mib: Option<u32>,
    /// Number of guest CPU cores.
    pub cpu_count: Option<u32>,
    /// Screen width in pixels.
    pub screen_width: Option<u32>,
    /// Screen height in pixels.
    pub screen_height: Option<u32>,
    /// Screen pixel density in DPI.
    pub screen_density: Option<u32>,
    /// Initial screen orientation.
    pub orientation: Option<ScreenOrientation>,
    /// Internal data partition size in mebibytes.
    pub storage_mib: Option<u32>,
    /// Virtual SD card size in mebibytes (`0` disables the SD card).
    pub sdcard_mib: Option<u32>,
    /// Dalvik/ART VM heap size in mebibytes.
    pub vm_heap_mib: Option<u32>,
    /// GPU acceleration mode.
    pub gpu_mode: Option<GpuMode>,
    /// Whether to show the device frame around the emulator window.
    pub device_frame: Option<bool>,
}

impl HardwareConfig {
    /// Returns whether no hardware overrides were selected.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Validates that specified numeric dimensions and capacities are non-zero.
    pub fn validate(&self) -> Result<(), crate::error::Error> {
        use crate::error::{Error, ErrorCode};
        for (value, label) in [
            (self.ram_mib, "ram_mib"),
            (self.cpu_count, "cpu_count"),
            (self.screen_width, "screen_width"),
            (self.screen_height, "screen_height"),
            (self.screen_density, "screen_density"),
            (self.storage_mib, "storage_mib"),
            (self.vm_heap_mib, "vm_heap_mib"),
        ] {
            if value == Some(0) {
                return Err(Error::new(
                    ErrorCode::InvalidInput,
                    format!("{label} must be greater than zero"),
                ));
            }
        }
        Ok(())
    }
}

/// Initial screen orientation of a virtual device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ScreenOrientation {
    /// Portrait screen orientation.
    Portrait,
    /// Landscape screen orientation.
    Landscape,
}

impl ScreenOrientation {
    /// Returns the `config.ini` value for `hw.initialOrientation`.
    pub fn as_ini_str(self) -> &'static str {
        match self {
            Self::Portrait => "portrait",
            Self::Landscape => "landscape",
        }
    }
}

/// GPU emulation mode for a virtual device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum GpuMode {
    /// Let the emulator choose the GPU backend automatically.
    Auto,
    /// Use host hardware GPU acceleration.
    Host,
    /// Use software rendering (`swiftshader_indirect`).
    Software,
    /// Disable GPU emulation (`hw.gpu.enabled=no`).
    Off,
}

impl GpuMode {
    /// Returns `(hw.gpu.enabled, hw.gpu.mode)` values for `config.ini`.
    pub fn ini_values(self) -> (&'static str, &'static str) {
        match self {
            Self::Auto => ("yes", "auto"),
            Self::Host => ("yes", "host"),
            Self::Software => ("yes", "swiftshader_indirect"),
            Self::Off => ("no", "off"),
        }
    }
}

/// Default boot mode stored in an AVD's configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DefaultBootMode {
    /// Boot from the quick-boot snapshot when available.
    Quick,
    /// Always perform a cold boot.
    Cold,
}

impl DefaultBootMode {
    /// Returns the stable snake-case identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Quick => "quick",
            Self::Cold => "cold",
        }
    }

    /// Returns `(forceColdBoot, forceFastBoot, forceChosenSnapshotBoot)` values for `config.ini`.
    pub fn ini_values(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Quick => ("no", "yes", "no"),
            Self::Cold => ("yes", "no", "no"),
        }
    }
}

/// Metadata for one saved emulator snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    /// Stable snapshot identifier.
    pub id: SnapshotId,
    /// Total disk size of the snapshot directory in bytes.
    pub size_bytes: Field<u64>,
}

/// Options that alter emulator startup behavior.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct StartOptions {
    /// Disable loading a saved quick-boot state.
    pub cold: bool,
    /// Disable saving quick-boot state on exit.
    pub no_snapshot_save: bool,
    /// Specific named snapshot to load at startup.
    pub snapshot: Option<SnapshotId>,
    /// Reset writable device data before startup.
    pub wipe_data: bool,
    /// Start without a graphical window.
    pub headless: bool,
    /// Permit another instance of the same AVD.
    pub multi_instance: bool,
}

impl StartOptions {
    /// Returns whether no startup overrides were selected.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Validates that startup options do not violate storage invariants.
    pub fn validate(&self) -> Result<(), crate::error::Error> {
        use crate::error::{Error, ErrorCode};
        if self.wipe_data && self.multi_instance {
            return Err(Error::new(
                ErrorCode::InvalidInput,
                "wipe_data cannot be combined with multi_instance",
            ));
        }
        if self.cold && self.snapshot.is_some() {
            return Err(Error::new(
                ErrorCode::InvalidInput,
                "cold cannot be combined with snapshot",
            ));
        }
        if self.wipe_data && self.snapshot.is_some() {
            return Err(Error::new(
                ErrorCode::InvalidInput,
                "wipe_data cannot be combined with snapshot",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::PackageKind;

    #[test]
    fn package_filter_defaults_to_host_abi_for_system_images() {
        let arm_img = PackageId::parse("system-images/android-36/google_apis/arm64-v8a").unwrap();
        let x86_img = PackageId::parse("system-images/android-36/google_apis/x86_64").unwrap();
        let emulator = PackageId::parse("emulator").unwrap();

        let default_filter = PackageFilter::default();
        assert!(default_filter.matches(&arm_img, Some("arm64-v8a")));
        assert!(!default_filter.matches(&x86_img, Some("arm64-v8a")));
        assert!(default_filter.matches(&emulator, Some("arm64-v8a")));

        let all_abis = PackageFilter {
            all_abis: true,
            ..PackageFilter::default()
        };
        assert!(all_abis.matches(&x86_img, Some("arm64-v8a")));

        let api_tag_filter = PackageFilter {
            kind: Some(PackageKind::SystemImage),
            api: Some("android-36".into()),
            tag: Some("google_apis".into()),
            abi: Some("x86_64".into()),
            all_abis: false,
        };
        assert!(api_tag_filter.matches(&x86_img, Some("arm64-v8a")));
        assert!(!api_tag_filter.matches(&arm_img, Some("arm64-v8a")));
        assert!(!api_tag_filter.matches(&emulator, Some("arm64-v8a")));
    }

    #[test]
    fn start_options_reject_wipe_data_with_multi_instance() {
        assert!(StartOptions::default().validate().is_ok());
        assert!(StartOptions {
            cold: true,
            no_snapshot_save: true,
            snapshot: None,
            headless: true,
            multi_instance: true,
            wipe_data: false,
        }
        .validate()
        .is_ok());

        let error = StartOptions {
            wipe_data: true,
            multi_instance: true,
            ..StartOptions::default()
        }
        .validate()
        .unwrap_err();
        assert_eq!(error.code, crate::error::ErrorCode::InvalidInput);

        let snapshot_conflict = StartOptions {
            cold: true,
            snapshot: Some(SnapshotId::new("clean_boot").unwrap()),
            ..StartOptions::default()
        }
        .validate()
        .unwrap_err();
        assert_eq!(
            snapshot_conflict.code,
            crate::error::ErrorCode::InvalidInput
        );

        let wipe_snapshot_conflict = StartOptions {
            wipe_data: true,
            snapshot: Some(SnapshotId::new("clean_boot").unwrap()),
            ..StartOptions::default()
        }
        .validate()
        .unwrap_err();
        assert_eq!(
            wipe_snapshot_conflict.code,
            crate::error::ErrorCode::InvalidInput
        );

        let partial: StartOptions =
            serde_json::from_str(r#"{"snapshot":"ci_ready","no_snapshot_save":true}"#).unwrap();
        assert_eq!(
            partial,
            StartOptions {
                snapshot: Some(SnapshotId::new("ci_ready").unwrap()),
                no_snapshot_save: true,
                ..StartOptions::default()
            }
        );
    }
}
