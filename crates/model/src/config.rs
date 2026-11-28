use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, ErrorCode};

/// Stable implementation identifier recognized by [`ToolPreference`] and capability routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ImplementationId {
    /// Host environment and filesystem discovery probe.
    PlatformProbe,
    /// Direct AVD directory and `.ini` file operations.
    AvdFiles,
    /// Official `android` CLI binary.
    AndroidCli,
    /// Direct inspection of installed SDK `source.properties` files.
    InstalledSdkFiles,
    /// Emulator runtime discovery files paired with `adb`.
    RuntimeDiscovery,
    /// Official `emulator` binary.
    EmulatorBinary,
    /// `adb emu kill` shutdown command.
    AdbEmuKill,
    /// `adb emu avd snapshot` commands.
    AdbEmuSnapshot,
    /// Legacy/current `cmdline-tools` `sdkmanager`.
    SdkManager,
    /// Legacy/current `cmdline-tools` `avdmanager`.
    AvdManager,
}

impl ImplementationId {
    /// Every known implementation identifier in declaration order.
    pub const ALL: &'static [Self] = &[
        Self::PlatformProbe,
        Self::AvdFiles,
        Self::AndroidCli,
        Self::InstalledSdkFiles,
        Self::RuntimeDiscovery,
        Self::EmulatorBinary,
        Self::AdbEmuKill,
        Self::AdbEmuSnapshot,
        Self::SdkManager,
        Self::AvdManager,
    ];

    /// Returns the stable snake-case identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PlatformProbe => "platform_probe",
            Self::AvdFiles => "avd_files",
            Self::AndroidCli => "android_cli",
            Self::InstalledSdkFiles => "installed_sdk_files",
            Self::RuntimeDiscovery => "runtime_discovery",
            Self::EmulatorBinary => "emulator_binary",
            Self::AdbEmuKill => "adb_emu_kill",
            Self::AdbEmuSnapshot => "adb_emu_snapshot",
            Self::SdkManager => "sdkmanager",
            Self::AvdManager => "avdmanager",
        }
    }

    /// Parses a stable snake-case implementation identifier.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == name)
    }
}

/// Stable implementation identifiers recognized by [`ToolPreference`].
pub const KNOWN_IMPLEMENTATIONS: &[&str] = &[
    ImplementationId::PlatformProbe.as_str(),
    ImplementationId::AvdFiles.as_str(),
    ImplementationId::AndroidCli.as_str(),
    ImplementationId::InstalledSdkFiles.as_str(),
    ImplementationId::RuntimeDiscovery.as_str(),
    ImplementationId::EmulatorBinary.as_str(),
    ImplementationId::AdbEmuKill.as_str(),
    ImplementationId::AdbEmuSnapshot.as_str(),
    ImplementationId::SdkManager.as_str(),
    ImplementationId::AvdManager.as_str(),
];

/// Whether SDK license prompts may be accepted automatically.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LicenseAcceptance {
    /// Never accept a license on behalf of the caller.
    #[default]
    Never,
    /// Allow configured operations to accept licenses.
    Allow,
}

/// Controls Android CLI metrics behavior.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AndroidCliMetrics {
    /// Preserve the tool's default metrics behavior.
    #[default]
    Inherit,
    /// Pass the Android CLI option that disables metrics.
    NoMetrics,
}

/// Caller-controlled side-effect policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    /// Whether operations may install missing dependencies implicitly.
    pub implicit_install: bool,
    /// Whether callers may request explicit SDK package installation, update, or removal.
    pub explicit_install: bool,
    /// License acceptance policy.
    pub license_acceptance: LicenseAcceptance,
    /// Whether plans may edit AVD files directly.
    pub file_operations: bool,
    /// Android CLI metrics policy.
    pub android_cli_metrics: AndroidCliMetrics,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            implicit_install: false,
            explicit_install: true,
            license_acceptance: LicenseAcceptance::Never,
            file_operations: true,
            android_cli_metrics: AndroidCliMetrics::Inherit,
        }
    }
}

impl Policy {
    /// Validates the policy settings.
    pub fn validate(&self) -> Result<(), Error> {
        Ok(())
    }
}

/// Ordered preferences for choosing among tool implementations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ToolPreference {
    /// Stable implementation identifiers in preference order.
    pub entries: Vec<String>,
}

impl ToolPreference {
    /// Validates that every preferred implementation identifier is recognized.
    pub fn validate(&self) -> Result<(), Error> {
        for entry in &self.entries {
            if ImplementationId::from_name(entry).is_none() {
                return Err(Error::new(
                    ErrorCode::InvalidInput,
                    format!("unknown tool_preference implementation: {entry}"),
                ));
            }
        }
        Ok(())
    }
}

/// Time limits for tool and lifecycle operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Timeouts {
    /// Maximum duration of a single CLI or `adb` query command.
    pub command_seconds: Option<u64>,
    /// Maximum duration to wait for an emulator to finish booting.
    #[serde(default)]
    pub boot_seconds: Option<u64>,
    /// Maximum duration to wait for a graceful emulator shutdown before escalating.
    #[serde(default)]
    pub stop_seconds: Option<u64>,
    /// Maximum duration of a snapshot save, load, or online delete command.
    #[serde(default)]
    pub snapshot_seconds: Option<u64>,
    /// Maximum duration of an SDK package install, update, or remove operation.
    #[serde(default)]
    pub package_seconds: Option<u64>,
}

impl Timeouts {
    /// Validates that every configured timeout is positive.
    pub fn validate(&self) -> Result<(), Error> {
        for (name, value) in [
            ("timeouts.command_seconds", self.command_seconds),
            ("timeouts.boot_seconds", self.boot_seconds),
            ("timeouts.stop_seconds", self.stop_seconds),
            ("timeouts.snapshot_seconds", self.snapshot_seconds),
            ("timeouts.package_seconds", self.package_seconds),
        ] {
            if value == Some(0) {
                return Err(Error::new(
                    ErrorCode::InvalidInput,
                    format!("{name} must be greater than zero"),
                ));
            }
        }
        Ok(())
    }
}

/// Configuration used to construct the public facade.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct KitConfig {
    /// Optional SDK root that overrides environment discovery.
    pub sdk_root: Option<PathBuf>,
    /// Policy governing side effects.
    pub policy: Policy,
    /// Tool implementation preferences.
    pub tool_preference: ToolPreference,
    /// Operation timeout overrides.
    pub timeouts: Timeouts,
    /// Optional directory for file transaction backups.
    pub backup_dir: Option<PathBuf>,
}

impl KitConfig {
    /// Validates that every selected option is supported and well-formed.
    pub fn validate(&self) -> Result<(), Error> {
        self.policy.validate()?;
        self.tool_preference.validate()?;
        self.timeouts.validate()?;
        if let Some(backup_dir) = &self.backup_dir {
            validate_clean_directory_path(backup_dir, "backup_dir")?;
        }
        Ok(())
    }
}

/// Validates that `path` is an absolute, non-root directory path without `.` or `..` components.
pub fn validate_clean_directory_path(path: &Path, label: &str) -> Result<(), Error> {
    if !path.is_absolute() {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            format!("{label} must be an absolute path"),
        ));
    }
    if path.file_name().is_none() {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            format!("{label} must not be the filesystem root"),
        ));
    }
    if path
        .components()
        .any(|component| matches!(component, Component::CurDir | Component::ParentDir))
    {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            format!("{label} must not contain relative path components"),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_policy_is_conservative_and_supported() {
        let policy = Policy::default();
        assert!(!policy.implicit_install);
        assert!(policy.explicit_install);
        assert_eq!(policy.license_acceptance, LicenseAcceptance::Never);
        assert!(policy.file_operations);
        assert_eq!(policy.android_cli_metrics, AndroidCliMetrics::Inherit);
        KitConfig::default().validate().unwrap();
    }

    #[test]
    fn non_default_policy_and_config_options_validate_when_well_formed() {
        let config = KitConfig {
            sdk_root: Some(PathBuf::from("/opt/android-sdk")),
            policy: Policy {
                implicit_install: true,
                explicit_install: false,
                license_acceptance: LicenseAcceptance::Allow,
                file_operations: false,
                android_cli_metrics: AndroidCliMetrics::NoMetrics,
            },
            tool_preference: ToolPreference {
                entries: vec!["android_cli".into(), "avd_files".into()],
            },
            timeouts: Timeouts {
                command_seconds: Some(45),
                boot_seconds: Some(180),
                stop_seconds: Some(15),
                snapshot_seconds: Some(120),
                package_seconds: Some(900),
            },
            backup_dir: Some(PathBuf::from("/tmp/avdkit-backups")),
        };
        config.validate().unwrap();
    }

    #[test]
    fn invalid_preferences_timeouts_and_backup_dirs_are_rejected() {
        let mut bad_pref = KitConfig::default();
        bad_pref.tool_preference.entries = vec!["unknown_tool".into()];
        assert_eq!(
            bad_pref.validate().unwrap_err().code,
            ErrorCode::InvalidInput
        );

        for mut bad_timeout in [
            KitConfig {
                timeouts: Timeouts {
                    command_seconds: Some(0),
                    ..Timeouts::default()
                },
                ..KitConfig::default()
            },
            KitConfig {
                timeouts: Timeouts {
                    boot_seconds: Some(0),
                    ..Timeouts::default()
                },
                ..KitConfig::default()
            },
            KitConfig {
                timeouts: Timeouts {
                    stop_seconds: Some(0),
                    ..Timeouts::default()
                },
                ..KitConfig::default()
            },
            KitConfig {
                timeouts: Timeouts {
                    snapshot_seconds: Some(0),
                    ..Timeouts::default()
                },
                ..KitConfig::default()
            },
            KitConfig {
                timeouts: Timeouts {
                    package_seconds: Some(0),
                    ..Timeouts::default()
                },
                ..KitConfig::default()
            },
        ] {
            assert_eq!(
                bad_timeout.validate().unwrap_err().code,
                ErrorCode::InvalidInput
            );
            bad_timeout.timeouts = Timeouts::default();
            assert!(bad_timeout.validate().is_ok());
        }

        for bad_dir in ["relative/backups", "/", "/tmp/../backups"] {
            let config = KitConfig {
                backup_dir: Some(PathBuf::from(bad_dir)),
                ..KitConfig::default()
            };
            assert_eq!(
                config.validate().unwrap_err().code,
                ErrorCode::InvalidInput,
                "expected invalid_input for {bad_dir}"
            );
        }
    }

    #[test]
    fn policy_values_have_stable_json_names() {
        assert_eq!(
            serde_json::to_value(LicenseAcceptance::Allow).unwrap(),
            "allow"
        );
        assert_eq!(
            serde_json::to_value(AndroidCliMetrics::NoMetrics).unwrap(),
            "no_metrics"
        );
        let from_enum: Vec<&str> = ImplementationId::ALL
            .iter()
            .copied()
            .map(ImplementationId::as_str)
            .collect();
        assert_eq!(from_enum, KNOWN_IMPLEMENTATIONS);
    }
}
