use model::{
    Capability, CapabilityId, CapabilityMatrix, CapabilityState, EnvironmentSnapshot, Error,
    Policy, Reason, ReasonCode, Remedy, ToolPreference, ToolState,
};

pub(crate) use model::ImplementationId as Implementation;

/// A static condition that must hold before an implementation can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Requirement {
    AndroidCli,
    SdkManager,
    AvdManager,
    Emulator,
    Adb,
    /// Host hardware virtualization acceleration (`HVF` on macOS, `KVM` on Linux).
    HardwareAcceleration,
    /// The Android CLI ignores a separate `ANDROID_AVD_HOME`, so AVDs it
    /// creates or removes must live under the Android user directory.
    AndroidCliAvdLayout,
    /// Caller policy must allow direct AVD file edits/deletions.
    FileOperations,
    /// Caller policy must allow explicit SDK package management.
    ExplicitInstall,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub(crate) implementation: Implementation,
    pub(crate) requirements: &'static [Requirement],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Route {
    pub(crate) candidates: Vec<Candidate>,
    pub(crate) implemented: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Router {
    policy: Policy,
    preferences: Vec<Implementation>,
}

impl Router {
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn with_config(policy: &Policy, tool_preference: &ToolPreference) -> Self {
        let mut preferences = Vec::new();
        for entry in &tool_preference.entries {
            if let Some(implementation) = Implementation::from_name(entry) {
                if !preferences.contains(&implementation) {
                    preferences.push(implementation);
                }
            }
        }
        Self {
            policy: policy.clone(),
            preferences,
        }
    }

    pub(crate) fn route(&self, id: CapabilityId) -> Route {
        use CapabilityId as Id;
        use Implementation as Impl;
        use Requirement as Req;

        let candidate = |implementation, requirements| Candidate {
            implementation,
            requirements,
        };
        let (mut candidates, implemented) = match id {
            Id::Environment | Id::Capabilities | Id::Refresh => {
                (vec![candidate(Impl::PlatformProbe, &[])], true)
            }
            Id::PackagesListInstalled => (vec![candidate(Impl::InstalledSdkFiles, &[])], true),
            Id::PackagesListAvailable => (
                vec![
                    candidate(Impl::AndroidCli, &[Req::AndroidCli]),
                    candidate(Impl::SdkManager, &[Req::SdkManager]),
                ],
                true,
            ),
            Id::PackagesInstall | Id::PackagesRemove | Id::PackagesUpdate => (
                vec![
                    candidate(Impl::AndroidCli, &[Req::AndroidCli, Req::ExplicitInstall]),
                    candidate(Impl::SdkManager, &[Req::SdkManager, Req::ExplicitInstall]),
                ],
                true,
            ),
            Id::DevicesList | Id::DevicesGet => (vec![candidate(Impl::AvdFiles, &[])], true),
            Id::DevicesProfiles => (
                vec![
                    candidate(Impl::AvdManager, &[Req::AvdManager]),
                    candidate(Impl::AndroidCli, &[Req::AndroidCli]),
                ],
                true,
            ),
            Id::DevicesPlanCreate | Id::DevicesPlanCreateCustomHardware => (
                vec![
                    candidate(
                        Impl::AvdManager,
                        &[
                            Req::AvdManager,
                            Req::Emulator,
                            Req::Adb,
                            Req::FileOperations,
                        ],
                    ),
                    candidate(
                        Impl::AndroidCli,
                        &[
                            Req::AndroidCli,
                            Req::Emulator,
                            Req::Adb,
                            Req::AndroidCliAvdLayout,
                            Req::FileOperations,
                        ],
                    ),
                ],
                true,
            ),
            Id::DevicesPlanEdit | Id::DevicesPlanMove | Id::DevicesPlanDuplicate => (
                vec![candidate(Impl::AvdFiles, &[Req::Adb, Req::FileOperations])],
                true,
            ),
            Id::DevicesDelete => (
                vec![
                    candidate(Impl::AvdManager, &[Req::AvdManager, Req::Adb]),
                    candidate(
                        Impl::AndroidCli,
                        &[Req::AndroidCli, Req::Adb, Req::AndroidCliAvdLayout],
                    ),
                ],
                true,
            ),
            Id::RuntimeRunning | Id::RuntimeBootStatus => {
                (vec![candidate(Impl::RuntimeDiscovery, &[Req::Adb])], true)
            }
            Id::RuntimeStart | Id::RuntimeStartCustom => (
                vec![candidate(
                    Impl::EmulatorBinary,
                    &[Req::HardwareAcceleration, Req::Emulator, Req::Adb],
                )],
                true,
            ),
            Id::RuntimeStop | Id::RuntimeStopAll => (
                vec![
                    candidate(Impl::AdbEmuKill, &[Req::Adb]),
                    candidate(Impl::AndroidCli, &[Req::AndroidCli]),
                ],
                true,
            ),
            Id::RuntimeLogs => (vec![candidate(Impl::AvdFiles, &[])], true),
            Id::SnapshotsList => (vec![candidate(Impl::AvdFiles, &[])], true),
            Id::SnapshotsSave | Id::SnapshotsLoad => {
                (vec![candidate(Impl::AdbEmuSnapshot, &[Req::Adb])], true)
            }
            Id::SnapshotsDelete => (
                vec![
                    candidate(Impl::AdbEmuSnapshot, &[Req::Adb]),
                    candidate(Impl::AvdFiles, &[Req::FileOperations]),
                ],
                true,
            ),
            _ => (Vec::new(), false),
        };
        if !self.preferences.is_empty() && candidates.len() > 1 {
            candidates.sort_by_key(|candidate| {
                self.preferences
                    .iter()
                    .position(|preferred| *preferred == candidate.implementation)
                    .unwrap_or(self.preferences.len())
            });
        }
        Route {
            candidates,
            implemented,
        }
    }

    pub(crate) fn matrix(&self, snapshot: &EnvironmentSnapshot) -> CapabilityMatrix {
        CapabilityMatrix {
            capabilities: CapabilityId::ALL
                .iter()
                .copied()
                .map(|id| Capability {
                    id,
                    state: self.state(id, snapshot),
                })
                .collect(),
        }
    }

    pub(crate) fn require_plan_recovery(
        &self,
        snapshot: &EnvironmentSnapshot,
    ) -> Result<(), Error> {
        let route = Route {
            candidates: vec![Candidate {
                implementation: Implementation::AvdFiles,
                requirements: &[Requirement::Adb, Requirement::FileOperations],
            }],
            implemented: true,
        };
        match self.route_state(&route, snapshot) {
            CapabilityState::Available { .. } => Ok(()),
            CapabilityState::Unavailable { reasons } => Err(Error::capability_unavailable(
                "incomplete plan recovery is unavailable",
                reasons,
            )),
        }
    }

    pub(crate) fn select(
        &self,
        id: CapabilityId,
        snapshot: &EnvironmentSnapshot,
    ) -> Result<Implementation, Error> {
        match self.state(id, snapshot) {
            CapabilityState::Available { implementation } => {
                Implementation::from_name(&implementation)
                    .ok_or_else(|| Error::not_implemented(id.as_str()))
            }
            CapabilityState::Unavailable { reasons } => Err(Error::capability_unavailable(
                format!("{} is unavailable", id.as_str()),
                reasons,
            )),
        }
    }

    fn state(&self, id: CapabilityId, snapshot: &EnvironmentSnapshot) -> CapabilityState {
        let route = self.route(id);
        self.route_state(&route, snapshot)
    }

    fn route_state(&self, route: &Route, snapshot: &EnvironmentSnapshot) -> CapabilityState {
        let selected = route
            .candidates
            .iter()
            .find(|candidate| is_available(candidate, snapshot, &self.policy));
        if let (true, Some(candidate)) = (route.implemented, selected) {
            return CapabilityState::Available {
                implementation: candidate.implementation.as_str().into(),
            };
        }

        let mut reasons = Vec::new();
        let probe_only = route
            .candidates
            .iter()
            .all(|candidate| candidate.implementation == Implementation::PlatformProbe);
        if !snapshot.host.supported && !probe_only {
            reasons.push(Reason::new(
                ReasonCode::PlatformNotSupported,
                "this host platform is not implemented yet",
            ));
        }
        if snapshot.host.supported && selected.is_none() {
            for candidate in &route.candidates {
                for requirement in candidate.requirements {
                    for reason in unmet_reasons(*requirement, snapshot, &self.policy) {
                        if !reasons.contains(&reason) {
                            reasons.push(reason);
                        }
                    }
                }
            }
        }
        if !route.implemented || reasons.is_empty() {
            reasons.push(Reason::not_implemented());
        }
        CapabilityState::Unavailable { reasons }
    }
}

fn is_available(candidate: &Candidate, snapshot: &EnvironmentSnapshot, policy: &Policy) -> bool {
    if candidate.implementation == Implementation::PlatformProbe {
        return true;
    }
    snapshot.host.supported
        && candidate
            .requirements
            .iter()
            .all(|requirement| unmet_reasons(*requirement, snapshot, policy).is_empty())
}

fn unmet_reasons(
    requirement: Requirement,
    snapshot: &EnvironmentSnapshot,
    policy: &Policy,
) -> Vec<Reason> {
    let name = match requirement {
        Requirement::AndroidCli => model::TOOL_ANDROID,
        Requirement::SdkManager => model::TOOL_SDKMANAGER,
        Requirement::AvdManager => model::TOOL_AVDMANAGER,
        Requirement::Emulator => model::TOOL_EMULATOR,
        Requirement::Adb => model::TOOL_ADB,
        Requirement::HardwareAcceleration => {
            return snapshot.acceleration.unmet_reasons();
        }
        Requirement::AndroidCliAvdLayout => {
            let expected = snapshot.paths.user_root.join("avd");
            if snapshot.paths.avd_root == expected {
                return Vec::new();
            }
            return vec![Reason::with_remedies(
                ReasonCode::NotImplemented,
                "Android CLI does not support a separate AVD directory",
                vec![Remedy::manual(
                    format!(
                        "set ANDROID_AVD_HOME to {} or unset ANDROID_AVD_HOME",
                        expected.display()
                    ),
                    Some(format!(
                        "export ANDROID_AVD_HOME={}",
                        ::environment::shell_quote(&expected.to_string_lossy())
                    )),
                )],
            )];
        }
        Requirement::FileOperations => {
            if policy.file_operations {
                return Vec::new();
            }
            return vec![Reason::with_remedies(
                ReasonCode::CapabilityUnavailable,
                "direct AVD file operations are disabled by policy.file_operations",
                vec![Remedy::manual(
                    "enable policy.file_operations in KitConfig",
                    None,
                )],
            )];
        }
        Requirement::ExplicitInstall => {
            if policy.explicit_install {
                return Vec::new();
            }
            return vec![Reason::with_remedies(
                ReasonCode::CapabilityUnavailable,
                "explicit SDK package management is disabled by policy.explicit_install",
                vec![Remedy::manual(
                    "enable policy.explicit_install in KitConfig",
                    None,
                )],
            )];
        }
    };
    match snapshot.tools.iter().find(|tool| tool.name == name) {
        Some(tool) if tool.state == ToolState::Available => Vec::new(),
        Some(tool) if !tool.reasons.is_empty() => tool
            .reasons
            .iter()
            .cloned()
            .map(|mut reason| {
                if reason.remedies.is_empty() {
                    reason.remedies = ::environment::tool_remedies(
                        name,
                        reason.code,
                        &snapshot.host,
                        &snapshot.paths.sdk_root,
                        tool.path.as_deref(),
                    );
                }
                reason
            })
            .collect(),
        Some(tool) if tool.state == ToolState::Unavailable => vec![Reason::with_remedies(
            ReasonCode::ToolNotReady,
            format!("{name} is not ready"),
            ::environment::tool_remedies(
                name,
                ReasonCode::ToolNotReady,
                &snapshot.host,
                &snapshot.paths.sdk_root,
                tool.path.as_deref(),
            ),
        )],
        _ => vec![Reason::with_remedies(
            ReasonCode::ToolNotFound,
            format!("{name} was not found"),
            ::environment::tool_remedies(
                name,
                ReasonCode::ToolNotFound,
                &snapshot.host,
                &snapshot.paths.sdk_root,
                None,
            ),
        )],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{
        AccelerationBackend, AccelerationStatus, CpuArchitecture, Field, Host, Platform,
        PlatformPaths, ToolSource, ToolStatus, ValueSource,
    };
    use std::path::PathBuf;

    fn snapshot(tool_names_present: &[&str]) -> EnvironmentSnapshot {
        EnvironmentSnapshot {
            host: Host {
                platform: Platform::MacOs,
                architecture: CpuArchitecture::Arm64,
                android_abi: Field::present("arm64-v8a".into()),
                supported: true,
            },
            acceleration: AccelerationStatus::available(AccelerationBackend::Hvf),
            paths: PlatformPaths {
                sdk_root: PathBuf::from("/sdk"),
                user_root: PathBuf::from("/user"),
                avd_root: PathBuf::from("/user/avd"),
                runtime_root: PathBuf::from("/runtime"),
                data_root: PathBuf::from("/data"),
            },
            sdk_root_source: ValueSource::PlatformDefault,
            environment: Vec::new(),
            tools: ["android", "adb", "emulator", "sdkmanager", "avdmanager"]
                .into_iter()
                .map(|name| ToolStatus {
                    name: name.into(),
                    path: tool_names_present
                        .contains(&name)
                        .then(|| PathBuf::from(format!("/bin/{name}"))),
                    version: Field::Unavailable,
                    state: if tool_names_present.contains(&name) {
                        ToolState::Available
                    } else {
                        ToolState::Missing
                    },
                    source: Some(ToolSource::SearchPath),
                    package: None,
                    reasons: Vec::new(),
                    diagnostic: None,
                })
                .collect(),
            legacy_tools: Vec::new(),
            installed_packages: Vec::new(),
            incomplete_plans: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    fn implementations(id: CapabilityId) -> Vec<Implementation> {
        Router::new()
            .route(id)
            .candidates
            .into_iter()
            .map(|candidate| candidate.implementation)
            .collect()
    }

    fn state(snapshot: &EnvironmentSnapshot, id: CapabilityId) -> CapabilityState {
        Router::new()
            .matrix(snapshot)
            .capability(id)
            .unwrap()
            .state
            .clone()
    }

    #[test]
    fn fixed_routes_match_default_preferences() {
        assert_eq!(
            implementations(CapabilityId::DevicesList),
            [Implementation::AvdFiles]
        );
        assert_eq!(
            implementations(CapabilityId::DevicesProfiles),
            [Implementation::AvdManager, Implementation::AndroidCli]
        );
        assert_eq!(
            implementations(CapabilityId::RuntimeStop),
            [Implementation::AdbEmuKill, Implementation::AndroidCli]
        );
        assert_eq!(
            implementations(CapabilityId::RuntimeStopAll),
            [Implementation::AdbEmuKill, Implementation::AndroidCli]
        );
        assert_eq!(
            implementations(CapabilityId::RuntimeStartCustom),
            [Implementation::EmulatorBinary]
        );
        assert_eq!(
            implementations(CapabilityId::DevicesPlanCreate),
            [Implementation::AvdManager, Implementation::AndroidCli]
        );
        assert_eq!(
            implementations(CapabilityId::DevicesPlanCreateCustomHardware),
            [Implementation::AvdManager, Implementation::AndroidCli]
        );
        for id in [
            CapabilityId::DevicesPlanEdit,
            CapabilityId::DevicesPlanMove,
            CapabilityId::DevicesPlanDuplicate,
        ] {
            assert_eq!(implementations(id), [Implementation::AvdFiles]);
            assert!(matches!(
                state(&snapshot(&["adb"]), id),
                CapabilityState::Available { implementation } if implementation == "avd_files"
            ));
        }
        assert_eq!(
            implementations(CapabilityId::DevicesDelete),
            [Implementation::AvdManager, Implementation::AndroidCli]
        );
        assert_eq!(
            implementations(CapabilityId::PackagesListInstalled),
            [Implementation::InstalledSdkFiles]
        );
        for id in [
            CapabilityId::PackagesListAvailable,
            CapabilityId::PackagesInstall,
            CapabilityId::PackagesRemove,
            CapabilityId::PackagesUpdate,
        ] {
            assert_eq!(
                implementations(id),
                [Implementation::AndroidCli, Implementation::SdkManager]
            );
            assert!(matches!(
                state(&snapshot(&["android"]), id),
                CapabilityState::Available { implementation } if implementation == "android_cli"
            ));
            assert!(matches!(
                state(&snapshot(&["sdkmanager"]), id),
                CapabilityState::Available { implementation } if implementation == "sdkmanager"
            ));
            assert!(matches!(
                state(&snapshot(&[]), id),
                CapabilityState::Unavailable { reasons }
                    if reasons.iter().any(|reason| reason.code == ReasonCode::ToolNotFound)
            ));
        }
    }

    #[test]
    fn create_capability_reports_every_tool_that_execution_needs() {
        assert!(matches!(
            state(&snapshot(&["android"]), CapabilityId::DevicesPlanCreate),
            CapabilityState::Unavailable { reasons }
                if reasons.iter().all(|reason| reason.code == ReasonCode::ToolNotFound)
        ));
        assert!(matches!(
            state(
                &snapshot(&["android", "emulator", "adb"]),
                CapabilityId::DevicesPlanCreate
            ),
            CapabilityState::Available { implementation } if implementation == "android_cli"
        ));
        assert!(matches!(
            state(
                &snapshot(&["avdmanager", "emulator", "adb"]),
                CapabilityId::DevicesPlanCreate
            ),
            CapabilityState::Available { implementation } if implementation == "avdmanager"
        ));
    }

    #[test]
    fn implemented_file_routes_do_not_require_tools() {
        let matrix = Router::new().matrix(&snapshot(&[]));
        for id in [
            CapabilityId::PackagesListInstalled,
            CapabilityId::DevicesList,
            CapabilityId::DevicesGet,
            CapabilityId::RuntimeLogs,
            CapabilityId::SnapshotsList,
        ] {
            assert!(matches!(
                matrix.capability(id).map(|entry| &entry.state),
                Some(CapabilityState::Available { .. })
            ));
        }
    }

    #[test]
    fn snapshot_mutation_capabilities_require_adb_with_offline_delete_fallback() {
        for id in [CapabilityId::SnapshotsSave, CapabilityId::SnapshotsLoad] {
            assert_eq!(implementations(id), [Implementation::AdbEmuSnapshot]);
            assert!(matches!(
                state(&snapshot(&["adb"]), id),
                CapabilityState::Available { implementation } if implementation == "adb_emu_snapshot"
            ));
            assert!(matches!(
                state(&snapshot(&[]), id),
                CapabilityState::Unavailable { reasons }
                    if reasons.iter().any(|reason| reason.code == ReasonCode::ToolNotFound)
            ));
        }

        assert_eq!(
            implementations(CapabilityId::SnapshotsDelete),
            [Implementation::AdbEmuSnapshot, Implementation::AvdFiles]
        );
        assert!(matches!(
            state(&snapshot(&["adb"]), CapabilityId::SnapshotsDelete),
            CapabilityState::Available { implementation } if implementation == "adb_emu_snapshot"
        ));
        assert!(matches!(
            state(&snapshot(&[]), CapabilityId::SnapshotsDelete),
            CapabilityState::Available { implementation } if implementation == "avd_files"
        ));
    }

    #[test]
    fn android_cli_must_be_ready_for_profiles() {
        let missing = Router::new().matrix(&snapshot(&[]));
        assert!(matches!(
            &missing
                .capability(CapabilityId::DevicesProfiles)
                .unwrap()
                .state,
            CapabilityState::Unavailable { reasons }
                if reasons.iter().any(|reason| reason.code == ReasonCode::ToolNotFound)
        ));

        let available = Router::new().matrix(&snapshot(&["android"]));
        assert!(matches!(
            &available
                .capability(CapabilityId::DevicesProfiles)
                .unwrap()
                .state,
            CapabilityState::Available { implementation } if implementation == "android_cli"
        ));
    }

    #[test]
    fn runtime_capabilities_require_their_complete_tool_sets() {
        let adb_only = Router::new().matrix(&snapshot(&["adb"]));
        assert!(matches!(
            &adb_only
                .capability(CapabilityId::RuntimeRunning)
                .unwrap()
                .state,
            CapabilityState::Available { .. }
        ));
        assert!(matches!(
            &adb_only
                .capability(CapabilityId::RuntimeStart)
                .unwrap()
                .state,
            CapabilityState::Unavailable { reasons }
                if reasons.iter().any(|reason| reason.code == ReasonCode::ToolNotFound)
        ));

        let complete = Router::new().matrix(&snapshot(&["adb", "emulator"]));
        assert!(matches!(
            &complete
                .capability(CapabilityId::RuntimeStart)
                .unwrap()
                .state,
            CapabilityState::Available { implementation }
                if implementation == "emulator_binary"
        ));

        let delete = Router::new().matrix(&snapshot(&["android", "adb"]));
        assert!(matches!(
            &delete
                .capability(CapabilityId::DevicesDelete)
                .unwrap()
                .state,
            CapabilityState::Available { implementation }
                if implementation == "android_cli"
        ));
    }

    #[test]
    fn android_cli_writes_reject_an_avd_root_it_ignores() {
        let mut android_only = snapshot(&["android", "emulator", "adb"]);
        android_only.paths.avd_root = PathBuf::from("/separate-avd");
        for id in [CapabilityId::DevicesPlanCreate, CapabilityId::DevicesDelete] {
            assert!(matches!(
                state(&android_only, id),
                CapabilityState::Unavailable { reasons }
                    if reasons.iter().any(|reason| reason.code == ReasonCode::NotImplemented)
            ));
        }

        let mut with_avdmanager = snapshot(&["avdmanager", "emulator", "adb"]);
        with_avdmanager.paths.avd_root = PathBuf::from("/separate-avd");
        for id in [CapabilityId::DevicesPlanCreate, CapabilityId::DevicesDelete] {
            assert!(matches!(
                state(&with_avdmanager, id),
                CapabilityState::Available { implementation } if implementation == "avdmanager"
            ));
        }
    }

    #[test]
    fn unsupported_platforms_keep_probe_access_and_reject_domain_routes() {
        let mut snapshot = snapshot(&["android", "adb", "emulator"]);
        snapshot.host.platform = Platform::Linux;
        snapshot.host.architecture = CpuArchitecture::X86_64;
        snapshot.host.supported = false;
        let matrix = Router::new().matrix(&snapshot);

        assert!(matches!(
            &matrix.capability(CapabilityId::Environment).unwrap().state,
            CapabilityState::Available { .. }
        ));
        assert!(matches!(
            &matrix
                .capability(CapabilityId::DevicesList)
                .unwrap()
                .state,
            CapabilityState::Unavailable { reasons }
                if reasons.iter().any(|reason| {
                    reason.code == ReasonCode::PlatformNotSupported
                })
        ));
    }

    #[test]
    fn linux_arm64_and_hardware_acceleration_gate_runtime_start() {
        let mut linux = snapshot(&["avdmanager", "sdkmanager", "adb", "emulator"]);
        linux.host.platform = Platform::Linux;
        linux.host.architecture = CpuArchitecture::Arm64;
        linux.host.supported = true;
        linux.acceleration = AccelerationStatus::available(AccelerationBackend::Kvm);

        for id in [
            CapabilityId::DevicesProfiles,
            CapabilityId::DevicesPlanCreate,
            CapabilityId::PackagesListAvailable,
            CapabilityId::RuntimeStart,
            CapabilityId::RuntimeStartCustom,
        ] {
            assert!(matches!(
                state(&linux, id),
                CapabilityState::Available { .. }
            ));
        }

        linux.acceleration =
            ::environment::acceleration_status(platform::AccelerationProbe::KvmPermissionDenied);
        for id in [
            CapabilityId::DevicesPlanCreate,
            CapabilityId::PackagesInstall,
            CapabilityId::RuntimeRunning,
            CapabilityId::RuntimeStop,
        ] {
            assert!(matches!(
                state(&linux, id),
                CapabilityState::Available { .. }
            ));
        }
        for id in [CapabilityId::RuntimeStart, CapabilityId::RuntimeStartCustom] {
            let CapabilityState::Unavailable { reasons } = state(&linux, id) else {
                panic!("expected {id:?} to be unavailable without KVM");
            };
            assert_eq!(reasons.len(), 1);
            assert_eq!(reasons[0].code, ReasonCode::AccelerationUnavailable);
            assert_eq!(
                reasons[0].remedies[0].command.as_deref(),
                Some("sudo usermod -aG kvm \"$(id -un)\"")
            );
        }
    }

    #[test]
    fn tool_preference_reorders_candidates_and_missing_tools_populate_remedies() {
        let router = Router::with_config(
            &Policy::default(),
            &ToolPreference {
                entries: vec!["android_cli".into(), "avd_files".into()],
            },
        );
        let both_present = snapshot(&["android", "adb"]);
        let matrix = router.matrix(&both_present);

        assert!(matches!(
            &matrix.capability(CapabilityId::RuntimeStop).unwrap().state,
            CapabilityState::Available { implementation } if implementation == "android_cli"
        ));
        assert!(matches!(
            &matrix.capability(CapabilityId::SnapshotsDelete).unwrap().state,
            CapabilityState::Available { implementation } if implementation == "avd_files"
        ));

        let strict_policy = Policy {
            file_operations: false,
            explicit_install: false,
            ..Policy::default()
        };
        let strict_router = Router::with_config(&strict_policy, &ToolPreference::default());
        let strict_matrix = strict_router.matrix(&snapshot(&["android"]));
        assert!(matches!(
            &strict_matrix
                .capability(CapabilityId::PackagesListAvailable)
                .unwrap()
                .state,
            CapabilityState::Available { .. }
        ));
        for disabled_id in [
            CapabilityId::PackagesInstall,
            CapabilityId::PackagesRemove,
            CapabilityId::PackagesUpdate,
            CapabilityId::SnapshotsDelete,
        ] {
            assert!(matches!(
                &strict_matrix.capability(disabled_id).unwrap().state,
                CapabilityState::Unavailable { reasons }
                    if reasons.iter().any(|r| r.code == ReasonCode::CapabilityUnavailable)
            ));
        }

        let missing = Router::new().matrix(&snapshot(&[]));
        let CapabilityState::Unavailable { reasons } = &missing
            .capability(CapabilityId::DevicesPlanCreate)
            .unwrap()
            .state
        else {
            panic!("expected unavailable");
        };
        assert_eq!(reasons.len(), 4);
        assert!(reasons.iter().all(|reason| !reason.remedies.is_empty()));
        assert!(reasons.iter().any(|reason| {
            reason
                .remedies
                .iter()
                .any(|remedy| remedy.kind == model::RemedyKind::Manual)
        }));
        assert!(reasons.iter().any(|reason| {
            reason.remedies.iter().any(|remedy| {
                remedy.kind == model::RemedyKind::LibraryOperation
                    && remedy.operation == Some(CapabilityId::PackagesInstall)
            })
        }));
    }
}
