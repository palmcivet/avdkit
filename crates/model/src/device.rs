use serde::{Deserialize, Serialize};

use crate::{
    field::Field,
    ids::{AvdId, PackageId, ProfileId, Revision, Serial},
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
            let expected = expected_api.strip_prefix("android-").unwrap_or(expected_api);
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

/// Optional hardware overrides for a device-creation request.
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
}

impl HardwareConfig {
    /// Returns whether no hardware overrides were selected.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Options that alter emulator startup behavior.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct StartOptions {
    /// Disable loading a saved quick-boot state.
    pub cold: bool,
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
}
