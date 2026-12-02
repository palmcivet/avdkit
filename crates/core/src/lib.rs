//! Public Rust facade.
//!
//! Methods that return an [`Operation`] start work on the ambient Tokio runtime
//! and must be called from within one; otherwise the operation completes
//! immediately with an `internal` error.

#![deny(missing_docs)]

mod backend;
mod executor;
mod operation;
mod packages;
mod planner;
mod routing;
mod runtime;
mod snapshots;

use std::{
    sync::{Arc, RwLock},
    time::Duration,
};

pub use executor::CustomStepRunner;
pub use model::{
    environment_prefix, test_avd_prefix, AccelerationBackend, AccelerationStatus,
    AndroidCliMetrics, AvdId, BootStatus, Capability, CapabilityId, CapabilityMatrix,
    CapabilityState, Compensation, CompensationResult, CorruptedDevice, CorruptedDeviceCode,
    CpuArchitecture, CreateDeviceDraft, DefaultBootMode, Device, Diagnostic, DuplicateDeviceDraft,
    EditDeviceDraft, EmulatorLogs, EnvironmentDiagnostic, EnvironmentDiagnosticCode,
    EnvironmentReport, EnvironmentSnapshot, EnvironmentValue, Error, ErrorCode, Event, Field,
    FormFactor, GpuMode, HardwareConfig, Host, ImplementationId, IncompletePlan, KitConfig,
    LicenseAcceptance, LogStream, ModelError, MoveDeviceDraft, OperationResult, Package,
    PackageFilter, PackageId, PackageKind, Plan, PlanIntent, PlanKind, PlanStep, PlanStepKind,
    Platform, PlatformPaths, Policy, Profile, ProfileId, Reason, ReasonCode, Remedy, RemedyKind,
    Revision, RunningInstance, ScreenOrientation, Serial, Snapshot, SnapshotId, StartOptions,
    Timeouts, ToolPreference, ToolSource, ToolState, ToolStatus, ValueSource,
    KNOWN_IMPLEMENTATIONS, PRODUCT_NAME,
};
pub use operation::Operation;
use routing::{Implementation, Router};

/// Thread-safe entry point for environment queries and AVD operations.
#[derive(Debug, Clone)]
pub struct Kit {
    config: KitConfig,
    report: Arc<RwLock<EnvironmentReport>>,
}

impl Kit {
    /// Constructs a facade and probes the environment on the current thread.
    ///
    /// Async callers should prefer [`Kit::new_async`] so filesystem discovery
    /// runs on the runtime's blocking pool.
    pub fn new(config: KitConfig) -> Result<Self, Error> {
        config.validate()?;
        let snapshot = probe_environment_sync(
            config.sdk_root.clone(),
            command_timeout_for(&config),
            config.policy.android_cli_metrics,
        )?;
        let report = report_from_snapshot(snapshot, &config.policy, &config.tool_preference);
        Ok(Self {
            config,
            report: Arc::new(RwLock::new(report)),
        })
    }

    /// Constructs a facade without blocking an async worker on discovery I/O.
    pub async fn new_async(config: KitConfig) -> Result<Self, Error> {
        config.validate()?;
        let snapshot = ::environment::discovery::probe_with_options(
            config.sdk_root.clone(),
            command_timeout_for(&config),
            config.policy.android_cli_metrics,
        )
        .await?;
        let report = report_from_snapshot(snapshot, &config.policy, &config.tool_preference);
        Ok(Self {
            config,
            report: Arc::new(RwLock::new(report)),
        })
    }

    /// Returns the validated configuration.
    pub fn config(&self) -> &KitConfig {
        &self.config
    }

    /// Returns the cached environment report.
    pub async fn environment(&self) -> Result<EnvironmentReport, Error> {
        self.read_report()
    }

    /// Returns the cached capability entries.
    pub async fn capabilities(&self) -> Result<Vec<Capability>, Error> {
        let report = self
            .report
            .read()
            .map_err(|_| Error::new(ErrorCode::Internal, "environment lock is poisoned"))?;
        Ok(report.capabilities.capabilities.clone())
    }

    /// Re-runs environment discovery on the async runtime's blocking pool.
    pub async fn refresh(&self) -> Result<EnvironmentReport, Error> {
        let snapshot = ::environment::discovery::probe_with_options(
            self.config.sdk_root.clone(),
            self.command_timeout(),
            self.config.policy.android_cli_metrics,
        )
        .await?;
        let report =
            report_from_snapshot(snapshot, &self.config.policy, &self.config.tool_preference);
        *self.write_report()? = report.clone();
        Ok(report)
    }

    /// Lists installed SDK packages.
    pub async fn list_installed(&self) -> Result<Vec<Package>, Error> {
        let (snapshot, implementation) = self.snapshot_for(CapabilityId::PackagesListInstalled)?;
        debug_assert_eq!(implementation, Implementation::InstalledSdkFiles);
        Ok(snapshot.installed_packages)
    }

    /// Lists SDK packages available for installation in the remote repository.
    pub async fn list_available(&self, filter: PackageFilter) -> Result<Vec<Package>, Error> {
        let (snapshot, implementation) = self.snapshot_for(CapabilityId::PackagesListAvailable)?;
        debug_assert!(matches!(
            implementation,
            Implementation::AndroidCli | Implementation::SdkManager
        ));
        packages::list_available(
            &snapshot,
            implementation,
            self.config.policy.android_cli_metrics,
            self.command_timeout(),
            &filter,
        )
        .await
    }

    /// Starts an SDK package installation operation.
    pub fn install(&self, package: PackageId) -> Operation {
        if let Err(error) = package.validate() {
            return Operation::failed(Error::from(error));
        }
        let (snapshot, implementation) = match self.snapshot_for(CapabilityId::PackagesInstall) {
            Ok(selected) => selected,
            Err(error) => return Operation::failed(error),
        };
        let policy = self.config.policy.clone();
        let package_timeout = self.package_timeout();
        let kit = self.clone();
        Operation::spawn(move |_operation_id, events, cancellation| {
            Box::pin(async move {
                let result = packages::execute_install(
                    package,
                    snapshot,
                    implementation,
                    policy,
                    package_timeout,
                    events,
                    cancellation,
                )
                .await?;
                kit.refresh_cached_sdk().await;
                Ok(result)
            })
        })
    }

    /// Starts an SDK package removal operation.
    pub fn remove(&self, package: PackageId) -> Operation {
        if let Err(error) = package.validate() {
            return Operation::failed(Error::from(error));
        }
        let (snapshot, implementation) = match self.snapshot_for(CapabilityId::PackagesRemove) {
            Ok(selected) => selected,
            Err(error) => return Operation::failed(error),
        };
        let policy = self.config.policy.clone();
        let package_timeout = self.package_timeout();
        let kit = self.clone();
        Operation::spawn(move |_operation_id, events, cancellation| {
            Box::pin(async move {
                let result = packages::execute_remove(
                    package,
                    snapshot,
                    implementation,
                    policy,
                    package_timeout,
                    events,
                    cancellation,
                )
                .await?;
                kit.refresh_cached_sdk().await;
                Ok(result)
            })
        })
    }

    /// Starts an SDK package update operation for one package or all installed packages.
    pub fn update(&self, package: Option<PackageId>) -> Operation {
        if let Some(ref id) = package {
            if let Err(error) = id.validate() {
                return Operation::failed(Error::from(error));
            }
        }
        let (snapshot, implementation) = match self.snapshot_for(CapabilityId::PackagesUpdate) {
            Ok(selected) => selected,
            Err(error) => return Operation::failed(error),
        };
        let policy = self.config.policy.clone();
        let package_timeout = self.package_timeout();
        let kit = self.clone();
        Operation::spawn(move |_operation_id, events, cancellation| {
            Box::pin(async move {
                let result = packages::execute_update(
                    package,
                    snapshot,
                    implementation,
                    policy,
                    package_timeout,
                    events,
                    cancellation,
                )
                .await?;
                kit.refresh_cached_sdk().await;
                Ok(result)
            })
        })
    }

    /// Scans AVD metadata files on the async runtime's blocking pool.
    pub async fn list_devices(&self) -> Result<Vec<Device>, Error> {
        let (snapshot, implementation) = self.snapshot_for(CapabilityId::DevicesList)?;
        debug_assert_eq!(implementation, Implementation::AvdFiles);
        tokio::task::spawn_blocking(move || {
            avdfs::AvdStore::new(snapshot.paths.avd_root, snapshot.paths.user_root)
                .list()
                .map(|devices| devices.into_iter().map(device_from_metadata).collect())
        })
        .await
        .map_err(blocking_task_error)?
    }

    /// Scans the AVD root for isolated corrupted AVD index entries.
    pub async fn list_corrupted_devices(&self) -> Result<Vec<CorruptedDevice>, Error> {
        let (snapshot, implementation) = self.snapshot_for(CapabilityId::DevicesList)?;
        debug_assert_eq!(implementation, Implementation::AvdFiles);
        tokio::task::spawn_blocking(move || {
            avdfs::AvdStore::new(snapshot.paths.avd_root, snapshot.paths.user_root).list_corrupted()
        })
        .await
        .map_err(blocking_task_error)?
    }

    /// Reads one AVD's metadata files on the async runtime's blocking pool.
    pub async fn get_device(&self, id: &AvdId) -> Result<Device, Error> {
        let (snapshot, implementation) = self.snapshot_for(CapabilityId::DevicesGet)?;
        debug_assert_eq!(implementation, Implementation::AvdFiles);
        let id = id.clone();
        tokio::task::spawn_blocking(move || {
            avdfs::AvdStore::new(snapshot.paths.avd_root, snapshot.paths.user_root)
                .get_with_size(&id)
                .map(device_from_metadata)
        })
        .await
        .map_err(blocking_task_error)?
    }

    /// Queries the selected tool (`avdmanager` or Android CLI) for available device profiles.
    pub async fn profiles(&self) -> Result<Vec<Profile>, Error> {
        let (snapshot, implementation) = self.snapshot_for(CapabilityId::DevicesProfiles)?;
        let environment = drivers::ToolEnvironment::from(&snapshot);
        let runner = process::Runner {
            default_timeout: self.command_timeout(),
        };
        if implementation == Implementation::AvdManager {
            let executable = backend::tool_path(&snapshot, model::TOOL_AVDMANAGER)?;
            let invocation =
                drivers::Invocation::avdmanager(executable, ["list".into(), "device".into()])
                    .with_environment(&environment);
            let output = drivers::execute(&runner, invocation).await?;
            return drivers::avdmanager::parse_devices(&output);
        }
        debug_assert_eq!(implementation, Implementation::AndroidCli);
        let executable = backend::tool_path(&snapshot, model::TOOL_ANDROID)?;
        let invocation = drivers::Invocation::android(
            executable,
            &snapshot.paths.sdk_root,
            self.config.policy.android_cli_metrics,
            ["emulator".into(), "create".into(), "--list-profiles".into()],
        )
        .with_environment(&environment);
        let output = drivers::execute(&runner, invocation).await?;
        Ok(profiles_from_ids(drivers::android::parse_profiles(
            &output,
        )?))
    }

    /// Compiles a serializable plan for creating an AVD.
    ///
    /// Compilation has no side effects and does not depend on installed tools;
    /// [`Kit::execute_plan`] checks the `devices_plan_create` or
    /// `devices_plan_create_custom_hardware` capability.
    pub fn plan_create(&self, draft: CreateDeviceDraft) -> Result<Plan, Error> {
        planner::compile_create(&draft)
    }

    /// Compiles a serializable plan for editing an existing AVD's configuration.
    pub fn plan_edit(&self, draft: EditDeviceDraft) -> Result<Plan, Error> {
        planner::compile_edit(&draft)
    }

    /// Compiles a serializable plan for renaming or relocating an existing AVD.
    pub fn plan_move(&self, draft: MoveDeviceDraft) -> Result<Plan, Error> {
        planner::compile_move(&draft)
    }

    /// Compiles a serializable plan for duplicating an existing AVD.
    pub fn plan_duplicate(&self, draft: DuplicateDeviceDraft) -> Result<Plan, Error> {
        planner::compile_duplicate(&draft)
    }

    /// Starts execution of a previously compiled plan.
    ///
    /// The plan's intent is recompiled and its step structure must match;
    /// step descriptions are presentation only and are not compared.
    pub fn execute_plan(&self, plan: Plan) -> Operation {
        self.execute_plan_internal(plan, None)
    }

    /// Starts execution of a previously compiled plan with a callback for
    /// `PlanStepKind::CallerCustom` steps.
    pub fn execute_plan_with_custom_steps(
        &self,
        plan: Plan,
        custom_runner: CustomStepRunner,
    ) -> Operation {
        self.execute_plan_internal(plan, Some(custom_runner))
    }

    /// Rolls back and cleans up any interrupted plan journals left behind by exited processes.
    pub fn recover_incomplete_plans(&self) -> Operation {
        let snapshot = match self.read_snapshot() {
            Ok(snapshot) => snapshot,
            Err(error) => return Operation::failed(error),
        };
        let router = Router::with_config(&self.config.policy, &self.config.tool_preference);
        if let Err(error) = router.require_plan_recovery(&snapshot) {
            return Operation::failed(error);
        }
        let options = self.execution_options();
        Operation::spawn(move |_operation_id, events, cancellation| {
            Box::pin(executor::execute_recover_plans(
                snapshot,
                options,
                events,
                cancellation,
            ))
        })
    }

    fn execute_plan_internal(
        &self,
        plan: Plan,
        custom_runner: Option<CustomStepRunner>,
    ) -> Operation {
        let (intent, custom_steps) = match planner::validate_plan(&plan) {
            Ok(validated) => validated,
            Err(error) => return Operation::failed(error),
        };
        if !custom_steps.is_empty() && custom_runner.is_none() {
            return Operation::failed(Error::new(
                ErrorCode::PreconditionFailed,
                "plan contains caller_custom steps; use execute_plan_with_custom_steps",
            ));
        }
        let required_capability = match &intent {
            PlanIntent::CreateDevice { draft } if draft.hardware.is_default() => {
                CapabilityId::DevicesPlanCreate
            }
            PlanIntent::CreateDevice { .. } => CapabilityId::DevicesPlanCreateCustomHardware,
            PlanIntent::EditDevice { .. } => CapabilityId::DevicesPlanEdit,
            PlanIntent::MoveDevice { .. } => CapabilityId::DevicesPlanMove,
            PlanIntent::DuplicateDevice { .. } => CapabilityId::DevicesPlanDuplicate,
            _ => return Operation::not_implemented("this plan intent"),
        };
        let (snapshot, implementation) = match self.snapshot_for(required_capability) {
            Ok(selected) => selected,
            Err(error) => return Operation::failed(error),
        };
        let mut options = self.execution_options();
        options.selected_implementation = Some(implementation);
        let refresh_after_create = self.config.policy.implicit_install;
        let kit = self.clone();
        let custom = executor::CustomStepContext {
            steps: custom_steps,
            runner: custom_runner,
        };
        Operation::spawn(move |operation_id, events, cancellation| match intent {
            PlanIntent::CreateDevice { draft } => Box::pin(async move {
                let result = executor::execute_create(
                    operation_id,
                    draft,
                    custom,
                    snapshot,
                    options,
                    events,
                    cancellation,
                )
                .await;
                if refresh_after_create {
                    kit.refresh_cached_sdk().await;
                }
                result
            }),
            PlanIntent::EditDevice { draft } => Box::pin(executor::execute_edit(
                operation_id,
                draft,
                custom,
                snapshot,
                options,
                events,
                cancellation,
            )),
            PlanIntent::MoveDevice { draft } => Box::pin(executor::execute_move(
                operation_id,
                draft,
                custom,
                snapshot,
                options,
                events,
                cancellation,
            )),
            PlanIntent::DuplicateDevice { draft } => Box::pin(executor::execute_duplicate(
                operation_id,
                draft,
                custom,
                snapshot,
                options,
                events,
                cancellation,
            )),
            _ => Box::pin(async { Err(Error::not_implemented("this plan intent")) }),
        })
    }

    /// Starts an operation that deletes an AVD.
    pub fn delete_device(&self, id: AvdId) -> Operation {
        let (snapshot, implementation) = match self.snapshot_for(CapabilityId::DevicesDelete) {
            Ok(selected) => selected,
            Err(error) => return Operation::failed(error),
        };
        let mut options = self.execution_options();
        options.selected_implementation = Some(implementation);
        Operation::spawn(move |_operation_id, events, cancellation| {
            Box::pin(executor::execute_delete(
                id,
                snapshot,
                options,
                events,
                cancellation,
            ))
        })
    }

    /// Lists discovered running emulator instances.
    pub async fn running(&self) -> Result<Vec<RunningInstance>, Error> {
        let (snapshot, implementation) = self.snapshot_for(CapabilityId::RuntimeRunning)?;
        debug_assert_eq!(implementation, Implementation::RuntimeDiscovery);
        let timeouts = runtime::LifecycleTimeouts::from_config(&self.config.timeouts);
        runtime::running(&snapshot, timeouts).await
    }

    /// Returns the current boot state of an AVD.
    pub async fn boot_status(&self, id: &AvdId) -> Result<BootStatus, Error> {
        let (snapshot, _) = self.snapshot_for(CapabilityId::RuntimeBootStatus)?;
        let timeouts = runtime::LifecycleTimeouts::from_config(&self.config.timeouts);
        runtime::boot_status(&snapshot, id, timeouts).await
    }

    /// Starts an emulator operation.
    pub fn start(&self, id: AvdId, options: StartOptions) -> Operation {
        if let Err(error) = options.validate() {
            return Operation::failed(error);
        }
        let capability = if options.is_default() {
            CapabilityId::RuntimeStart
        } else {
            CapabilityId::RuntimeStartCustom
        };
        let (snapshot, _) = match self.snapshot_for(capability) {
            Ok(selected) => selected,
            Err(error) => return Operation::failed(error),
        };
        let timeouts = runtime::LifecycleTimeouts::from_config(&self.config.timeouts);
        Operation::spawn(move |_operation_id, events, cancellation| {
            Box::pin(runtime::start(
                id,
                options,
                snapshot,
                timeouts,
                events,
                cancellation,
            ))
        })
    }

    /// Starts an operation that stops an emulator.
    pub fn stop(&self, id: AvdId) -> Operation {
        let (snapshot, use_adb, metrics) = match self.prepare_stop(CapabilityId::RuntimeStop) {
            Ok(prepared) => prepared,
            Err(error) => return Operation::failed(error),
        };
        let timeouts = runtime::LifecycleTimeouts::from_config(&self.config.timeouts);
        Operation::spawn(move |_operation_id, events, cancellation| {
            Box::pin(runtime::stop(
                id,
                snapshot,
                use_adb,
                metrics,
                timeouts,
                events,
                cancellation,
            ))
        })
    }

    /// Starts an operation that stops all running emulators.
    pub fn stop_all(&self) -> Operation {
        let (snapshot, use_adb, metrics) = match self.prepare_stop(CapabilityId::RuntimeStopAll) {
            Ok(prepared) => prepared,
            Err(error) => return Operation::failed(error),
        };
        let timeouts = runtime::LifecycleTimeouts::from_config(&self.config.timeouts);
        Operation::spawn(move |_operation_id, events, cancellation| {
            Box::pin(runtime::stop_all(
                snapshot,
                use_adb,
                metrics,
                timeouts,
                events,
                cancellation,
            ))
        })
    }

    /// Reads captured emulator stdout/stderr file locations and trailing lines for an AVD.
    pub async fn emulator_logs(
        &self,
        id: &AvdId,
        tail_lines: Option<u32>,
    ) -> Result<EmulatorLogs, Error> {
        let (snapshot, implementation) = self.snapshot_for(CapabilityId::RuntimeLogs)?;
        debug_assert_eq!(implementation, Implementation::AvdFiles);
        runtime::emulator_logs(&snapshot, id, tail_lines).await
    }

    /// Lists saved snapshots for an AVD.
    pub async fn list_snapshots(&self, id: &AvdId) -> Result<Vec<Snapshot>, Error> {
        let (snapshot, implementation) = self.snapshot_for(CapabilityId::SnapshotsList)?;
        debug_assert_eq!(implementation, Implementation::AvdFiles);
        snapshots::list(&snapshot, id).await
    }

    /// Starts an operation that saves a snapshot for a running AVD.
    pub fn save_snapshot(&self, id: AvdId, snapshot: SnapshotId) -> Operation {
        let (env_snapshot, implementation) = match self.snapshot_for(CapabilityId::SnapshotsSave) {
            Ok(selected) => selected,
            Err(error) => return Operation::failed(error),
        };
        debug_assert_eq!(implementation, Implementation::AdbEmuSnapshot);
        let timeouts = self.snapshot_timeouts();
        Operation::spawn(move |_operation_id, events, cancellation| {
            Box::pin(snapshots::execute_save(
                id,
                snapshot,
                env_snapshot,
                timeouts,
                events,
                cancellation,
            ))
        })
    }

    /// Starts an operation that loads a snapshot into a running AVD.
    pub fn load_snapshot(&self, id: AvdId, snapshot: SnapshotId) -> Operation {
        let (env_snapshot, implementation) = match self.snapshot_for(CapabilityId::SnapshotsLoad) {
            Ok(selected) => selected,
            Err(error) => return Operation::failed(error),
        };
        debug_assert_eq!(implementation, Implementation::AdbEmuSnapshot);
        let timeouts = self.snapshot_timeouts();
        Operation::spawn(move |_operation_id, events, cancellation| {
            Box::pin(snapshots::execute_load(
                id,
                snapshot,
                env_snapshot,
                timeouts,
                events,
                cancellation,
            ))
        })
    }

    /// Starts an operation that deletes a snapshot from an AVD.
    pub fn delete_snapshot(&self, id: AvdId, snapshot: SnapshotId) -> Operation {
        let (env_snapshot, implementation) = match self.snapshot_for(CapabilityId::SnapshotsDelete)
        {
            Ok(selected) => selected,
            Err(error) => return Operation::failed(error),
        };
        let use_adb = implementation == Implementation::AdbEmuSnapshot;
        debug_assert!(use_adb || implementation == Implementation::AvdFiles);
        let allow_file_operations = self.config.policy.file_operations;
        let timeouts = self.snapshot_timeouts();
        Operation::spawn(move |_operation_id, events, cancellation| {
            Box::pin(snapshots::execute_delete(
                id,
                snapshot,
                env_snapshot,
                use_adb,
                allow_file_operations,
                timeouts,
                events,
                cancellation,
            ))
        })
    }

    fn prepare_stop(
        &self,
        capability: CapabilityId,
    ) -> Result<(EnvironmentSnapshot, bool, AndroidCliMetrics), Error> {
        let (snapshot, implementation) = self.snapshot_for(capability)?;
        let use_adb = implementation == Implementation::AdbEmuKill;
        Ok((snapshot, use_adb, self.config.policy.android_cli_metrics))
    }

    fn command_timeout(&self) -> Duration {
        command_timeout_for(&self.config)
    }

    fn adb_query_timeout(&self) -> Duration {
        self.config
            .timeouts
            .command_seconds
            .map_or(runtime::ADB_QUERY_TIMEOUT, Duration::from_secs)
    }

    fn snapshot_timeouts(&self) -> snapshots::SnapshotTimeouts {
        snapshots::SnapshotTimeouts {
            snapshot: self
                .config
                .timeouts
                .snapshot_seconds
                .map_or(backend::SNAPSHOT_TIMEOUT, Duration::from_secs),
            adb_query: self.adb_query_timeout(),
        }
    }

    fn package_timeout(&self) -> Duration {
        self.config
            .timeouts
            .package_seconds
            .map_or(backend::PACKAGE_TIMEOUT, Duration::from_secs)
    }

    fn execution_options(&self) -> executor::ExecutionOptions {
        executor::ExecutionOptions {
            policy: self.config.policy.clone(),
            tool_preference: self.config.tool_preference.clone(),
            selected_implementation: None,
            command_timeout: self.command_timeout(),
            adb_query_timeout: self.adb_query_timeout(),
            package_timeout: self.package_timeout(),
            backup_dir: self.config.backup_dir.clone(),
        }
    }

    async fn refresh_cached_sdk(&self) {
        let Ok(mut snapshot) = self.read_snapshot() else {
            return;
        };
        let Ok(updated) = tokio::task::spawn_blocking(move || {
            ::environment::discovery::refresh_sdk_state(&mut snapshot);
            snapshot
        })
        .await
        else {
            return;
        };
        let report =
            report_from_snapshot(updated, &self.config.policy, &self.config.tool_preference);
        if let Ok(mut guard) = self.write_report() {
            *guard = report;
        }
    }

    fn read_report(&self) -> Result<EnvironmentReport, Error> {
        self.report
            .read()
            .map(|report| report.clone())
            .map_err(|_| Error::new(ErrorCode::Internal, "environment lock is poisoned"))
    }

    fn read_snapshot(&self) -> Result<EnvironmentSnapshot, Error> {
        self.report
            .read()
            .map(|report| report.snapshot.clone())
            .map_err(|_| Error::new(ErrorCode::Internal, "environment lock is poisoned"))
    }

    fn write_report(&self) -> Result<std::sync::RwLockWriteGuard<'_, EnvironmentReport>, Error> {
        self.report
            .write()
            .map_err(|_| Error::new(ErrorCode::Internal, "environment lock is poisoned"))
    }

    fn snapshot_for(
        &self,
        id: CapabilityId,
    ) -> Result<(EnvironmentSnapshot, Implementation), Error> {
        let report = self
            .report
            .read()
            .map_err(|_| Error::new(ErrorCode::Internal, "environment lock is poisoned"))?;
        match report
            .capabilities
            .capability(id)
            .map(|capability| &capability.state)
        {
            Some(CapabilityState::Available { implementation }) => {
                let parsed = Implementation::from_name(implementation)
                    .ok_or_else(|| Error::not_implemented(id.as_str()))?;
                Ok((report.snapshot.clone(), parsed))
            }
            Some(CapabilityState::Unavailable { reasons }) => Err(Error::capability_unavailable(
                format!("{} is unavailable", id.as_str()),
                reasons.clone(),
            )),
            None => Err(Error::not_implemented(id.as_str())),
        }
    }
}

fn command_timeout_for(config: &KitConfig) -> Duration {
    config
        .timeouts
        .command_seconds
        .map_or(backend::COMMAND_TIMEOUT, Duration::from_secs)
}

fn report_from_snapshot(
    snapshot: EnvironmentSnapshot,
    policy: &Policy,
    tool_preference: &ToolPreference,
) -> EnvironmentReport {
    EnvironmentReport {
        capabilities: Router::with_config(policy, tool_preference).matrix(&snapshot),
        snapshot,
    }
}

fn blocking_task_error(error: tokio::task::JoinError) -> Error {
    Error::new(
        ErrorCode::Internal,
        format!("blocking task failed: {error}"),
    )
}

fn probe_environment_sync(
    sdk_root: Option<std::path::PathBuf>,
    command_timeout: Duration,
    metrics: AndroidCliMetrics,
) -> Result<EnvironmentSnapshot, Error> {
    let probe = move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| {
                Error::new(
                    ErrorCode::Internal,
                    format!("create environment probe runtime: {error}"),
                )
            })?
            .block_on(::environment::discovery::probe_with_options(
                sdk_root,
                command_timeout,
                metrics,
            ))
    };
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::spawn(probe)
            .join()
            .map_err(|_| Error::new(ErrorCode::Internal, "environment probe thread panicked"))?
    } else {
        probe()
    }
}

fn profiles_from_ids(ids: Vec<ProfileId>) -> Vec<Profile> {
    ids.into_iter()
        .map(|id| {
            let form_factor =
                FormFactor::from_profile_id(id.as_str()).map_or(Field::Unavailable, Field::present);
            Profile {
                id,
                display_name: Field::Unavailable,
                oem: Field::Unavailable,
                tag: Field::Unavailable,
                form_factor,
            }
        })
        .collect()
}

fn device_from_metadata(metadata: avdfs::AvdMetadata) -> Device {
    Device {
        id: metadata.id,
        ini_path: metadata.ini_path,
        avd_path: metadata.directory,
        display_name: metadata
            .display_name
            .map_or(Field::Unavailable, Field::present),
        profile: metadata.profile.map_or(Field::Unavailable, Field::present),
        image: metadata.image.map_or(Field::Unavailable, Field::present),
        target: metadata.target.map_or(Field::Unavailable, Field::present),
        hardware: metadata.hardware,
        default_boot: metadata
            .default_boot
            .map_or(Field::Unavailable, Field::present),
        size_bytes: metadata
            .size_bytes
            .map_or(Field::Unavailable, Field::present),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{HardwareConfig, PackageKind, ProfileId};

    fn assert_send_sync<T: Send + Sync>() {}

    fn kit() -> Kit {
        Kit::new(KitConfig::default()).unwrap()
    }

    fn draft() -> CreateDeviceDraft {
        CreateDeviceDraft {
            id: AvdId::new("phone_one").unwrap(),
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
        }
    }

    #[test]
    fn kit_is_send_sync() {
        assert_send_sync::<Kit>();
    }

    #[test]
    fn accepts_supported_non_default_configuration_and_rejects_invalid_inputs() {
        let mut config = KitConfig::default();
        config.policy.implicit_install = true;
        config.policy.explicit_install = false;
        config.policy.license_acceptance = LicenseAcceptance::Allow;
        config.policy.file_operations = false;
        config.policy.android_cli_metrics = AndroidCliMetrics::NoMetrics;
        config.tool_preference.entries = vec!["android_cli".into(), "avd_files".into()];
        config.timeouts.command_seconds = Some(45);
        config.timeouts.boot_seconds = Some(180);
        config.timeouts.stop_seconds = Some(15);
        config.timeouts.snapshot_seconds = Some(120);
        config.timeouts.package_seconds = Some(900);
        config.backup_dir = Some("/tmp/avdkit-custom-backups".into());
        let strict_kit = Kit::new(config).unwrap();
        let caps = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(strict_kit.capabilities())
            .unwrap();
        assert!(caps
            .iter()
            .find(|cap| cap.id == CapabilityId::DevicesPlanEdit)
            .is_some_and(|cap| matches!(cap.state, CapabilityState::Unavailable { .. })));

        let mut invalid = KitConfig::default();
        invalid.tool_preference.entries = vec!["invalid_impl".into()];
        let error = Kit::new(invalid).unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidInput);
    }

    #[test]
    fn plan_create_compiles_a_serializable_plan() {
        let plan = kit().plan_create(draft()).unwrap();
        assert_eq!(plan.id, "create:phone_one");
        assert_eq!(plan.steps.len(), 4);
        let encoded = serde_json::to_value(&plan).unwrap();
        assert_eq!(encoded["kind"], "create_device");
        assert!(encoded["steps"].as_array().unwrap()[0]["compensation"].is_object());
    }

    #[test]
    fn plan_create_supports_custom_hardware_and_rejects_zero_values() {
        let mut custom = draft();
        custom.hardware.ram_mib = Some(4096);
        let plan = kit().plan_create(custom).unwrap();
        assert_eq!(plan.steps.len(), 5);

        let mut invalid = draft();
        invalid.hardware.ram_mib = Some(0);
        let error = kit().plan_create(invalid).unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidInput);
    }

    #[tokio::test]
    async fn execute_plan_rejects_a_plan_changed_after_compilation() {
        let kit = kit();
        let mut plan = kit.plan_create(draft()).unwrap();
        plan.steps.remove(1);
        let operation = kit.execute_plan(plan);
        let error = operation.result().await.unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidInput);
    }

    #[test]
    fn profile_without_a_tool_display_name_is_explicitly_unavailable() {
        let profiles = profiles_from_ids(vec![ProfileId::new("medium_phone").unwrap()]);
        assert_eq!(profiles[0].id.as_str(), "medium_phone");
        assert!(profiles[0].display_name.as_value().is_none());
        assert!(profiles[0].oem.as_value().is_none());
        assert!(profiles[0].tag.as_value().is_none());
        assert_eq!(profiles[0].form_factor.as_value(), Some(&FormFactor::Phone));
    }

    #[test]
    fn avd_metadata_maps_missing_values_to_unavailable_fields() {
        let device = device_from_metadata(avdfs::AvdMetadata {
            id: AvdId::new("phone").unwrap(),
            ini_path: "/unused.ini".into(),
            directory: "/unused".into(),
            display_name: Some("Phone".into()),
            profile: None,
            image: None,
            target: Some("android-36".into()),
            hardware: HardwareConfig::default(),
            default_boot: None,
            size_bytes: None,
        });
        assert_eq!(device.ini_path, std::path::PathBuf::from("/unused.ini"));
        assert_eq!(device.avd_path, std::path::PathBuf::from("/unused"));
        assert_eq!(
            device.display_name.as_value().map(String::as_str),
            Some("Phone")
        );
        assert!(device.profile.as_value().is_none());
        assert!(device.image.as_value().is_none());
        assert_eq!(
            device.target.as_value().map(String::as_str),
            Some("android-36")
        );
        assert!(device.hardware.is_default());
        assert!(device.default_boot.as_value().is_none());
        assert!(device.size_bytes.as_value().is_none());
    }

    #[tokio::test]
    async fn unavailable_operation_completes() {
        let operation = Operation::not_implemented("unavailable probe");
        assert!(operation.next_event().await.is_none());
        let error = operation.result().await.unwrap_err();
        assert_eq!(error.code, ErrorCode::CapabilityUnavailable);
    }

    #[tokio::test]
    async fn operation_can_be_cancelled() {
        let operation = Operation::cancellable();
        operation.cancel();
        let error = operation.result().await.unwrap_err();
        assert_eq!(error.code, ErrorCode::Cancelled);
    }

    #[tokio::test]
    async fn start_rejects_unavailable_hardware_acceleration_immediately() {
        let kit = kit();
        {
            let mut report = kit.report.write().unwrap();
            report.snapshot.host = Host {
                platform: Platform::Linux,
                architecture: CpuArchitecture::Arm64,
                android_abi: Field::present("arm64-v8a".into()),
                supported: true,
            };
            report.snapshot.acceleration =
                ::environment::acceleration_status(platform::AccelerationProbe::KvmMissing);
            report.snapshot.tools = [model::TOOL_EMULATOR, model::TOOL_ADB]
                .into_iter()
                .map(|name| ToolStatus {
                    name: name.into(),
                    path: Some(format!("/sdk/{name}").into()),
                    version: Field::Unavailable,
                    state: ToolState::Available,
                    source: Some(ToolSource::SdkPackage),
                    package: None,
                    reasons: Vec::new(),
                    diagnostic: None,
                })
                .collect();
            *report = report_from_snapshot(
                report.snapshot.clone(),
                &kit.config.policy,
                &kit.config.tool_preference,
            );
        }

        let id = AvdId::new(format!("{}no_accel", test_avd_prefix())).unwrap();
        for options in [
            StartOptions::default(),
            StartOptions {
                headless: true,
                ..StartOptions::default()
            },
        ] {
            let operation = kit.start(id.clone(), options);
            assert!(operation.next_event().await.is_none());
            let error = operation.result().await.unwrap_err();
            assert_eq!(error.code, ErrorCode::CapabilityUnavailable);
            assert_eq!(error.reasons.len(), 1);
            assert_eq!(error.reasons[0].code, ReasonCode::AccelerationUnavailable);
        }
    }

    #[tokio::test]
    async fn environment_queries_are_available() {
        let kit = kit();
        let report = kit.environment().await.unwrap();
        let capabilities = kit.capabilities().await.unwrap();
        assert_eq!(capabilities.len(), report.capabilities.capabilities.len());
        assert!(CapabilityId::ALL
            .iter()
            .all(|id| report.capabilities.capability(*id).is_some()));
        kit.refresh().await.unwrap();
    }
}
