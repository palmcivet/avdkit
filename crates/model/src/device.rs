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
    /// User-facing display name.
    pub display_name: Field<String>,
    /// Hardware profile used by the AVD.
    pub profile: Field<ProfileId>,
    /// System image selected by the AVD.
    pub image: Field<PackageId>,
    /// Android target recorded by the AVD.
    pub target: Field<String>,
}

/// A device profile offered by an Android tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    /// Stable profile identifier.
    pub id: ProfileId,
    /// User-facing profile name, when supplied by the tool.
    pub display_name: Field<String>,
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
