//! UniFFI foreign-language binding boundary.
//!
//! Core enums are `#[non_exhaustive]`, while foreign enums are frozen. Values
//! added by a newer core map to an existing fallback where one is meaningful,
//! and otherwise to an explicit `Unknown` case.

use std::{path::PathBuf, sync::Arc};

use kit as core;
use thiserror::Error as ThisError;

uniffi::setup_scaffolding!();

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ErrorCode {
    ToolNotFound,
    CapabilityUnavailable,
    PreconditionFailed,
    DeviceRunning,
    DeviceNotFound,
    NameConflict,
    PackageNotFound,
    LaunchFailed,
    ToolOutputUnrecognized,
    Timeout,
    Cancelled,
    PlatformNotSupported,
    InvalidInput,
    Internal,
}

#[derive(Debug, ThisError, uniffi::Error)]
pub enum BindingError {
    #[error("{0}")]
    ToolNotFound(String),
    #[error("{0}")]
    CapabilityUnavailable(String),
    #[error("{0}")]
    PreconditionFailed(String),
    #[error("{0}")]
    DeviceRunning(String),
    #[error("{0}")]
    DeviceNotFound(String),
    #[error("{0}")]
    NameConflict(String),
    #[error("{0}")]
    PackageNotFound(String),
    #[error("{0}")]
    LaunchFailed(String),
    #[error("{0}")]
    ToolOutputUnrecognized(String),
    #[error("{0}")]
    Timeout(String),
    #[error("{0}")]
    Cancelled(String),
    #[error("{0}")]
    PlatformNotSupported(String),
    #[error("{0}")]
    InvalidInput(String),
    #[error("{0}")]
    Internal(String),
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ErrorRecord {
    pub code: ErrorCode,
    pub message: String,
    pub details_json: String,
}

#[derive(Debug, Clone, Copy, uniffi::Enum)]
pub enum FieldState {
    Present,
    Unavailable,
    Inapplicable,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct StringField {
    pub state: FieldState,
    pub value: Option<String>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct U32Field {
    pub state: FieldState,
    pub value: Option<u32>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct U64Field {
    pub state: FieldState,
    pub value: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Platform {
    MacOs,
    Linux,
    Unsupported,
}

#[derive(Debug, Clone, Copy, uniffi::Enum)]
pub enum CpuArchitecture {
    Arm64,
    X86_64,
    Other,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Host {
    pub platform: Platform,
    pub architecture: CpuArchitecture,
    pub android_abi: StringField,
    pub supported: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AccelerationBackend {
    Hvf,
    Kvm,
    Unknown,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct AccelerationStatus {
    pub backend: Option<AccelerationBackend>,
    pub available: bool,
    pub reasons: Vec<Reason>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct PlatformPaths {
    pub sdk_root: String,
    pub user_root: String,
    pub avd_root: String,
    pub runtime_root: String,
    pub data_root: String,
}

#[derive(Debug, Clone, Copy, uniffi::Enum)]
pub enum ValueSource {
    CallerOverride,
    ProcessEnvironment,
    LoginShell,
    AndroidCli,
    PlatformDefault,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct EnvironmentValue {
    pub name: String,
    pub value: String,
    pub source: ValueSource,
}

#[derive(Debug, Clone, Copy, uniffi::Enum)]
pub enum ToolState {
    Missing,
    Available,
    Unavailable,
    ReportOnly,
}

#[derive(Debug, Clone, Copy, uniffi::Enum)]
pub enum ToolSource {
    SearchPath,
    SdkPackage,
    LegacyToolsBin,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Diagnostic {
    pub command: Option<String>,
    pub stdout: Option<String>,
    pub stderr: Option<String>,
    pub exit_status: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CapabilityId {
    Environment,
    Capabilities,
    Refresh,
    PackagesListInstalled,
    PackagesListAvailable,
    PackagesInstall,
    PackagesRemove,
    PackagesUpdate,
    DevicesList,
    DevicesGet,
    DevicesProfiles,
    DevicesPlanCreate,
    DevicesPlanCreateCustomHardware,
    DevicesPlanEdit,
    DevicesPlanMove,
    DevicesPlanDuplicate,
    DevicesDelete,
    RuntimeRunning,
    RuntimeBootStatus,
    RuntimeStart,
    RuntimeStartCustom,
    RuntimeStop,
    RuntimeStopAll,
    RuntimeLogs,
    SnapshotsList,
    SnapshotsSave,
    SnapshotsLoad,
    SnapshotsDelete,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ReasonCode {
    NotImplemented,
    ToolNotFound,
    ToolNotReady,
    PlatformNotSupported,
    CapabilityUnavailable,
    AccelerationUnavailable,
    StaleLock,
    GpuInitializationFailed,
    InvalidArguments,
    InsufficientDiskSpace,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RemedyKind {
    LibraryOperation,
    Manual,
    Unknown,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Remedy {
    pub message: String,
    pub command: Option<String>,
    pub kind: RemedyKind,
    pub operation: Option<CapabilityId>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Reason {
    pub code: ReasonCode,
    pub message: String,
    pub remedies: Vec<Remedy>,
}

#[derive(Debug, Clone, uniffi::Enum)]
pub enum CapabilityState {
    Available { implementation: String },
    Unavailable { reasons: Vec<Reason> },
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Capability {
    pub id: CapabilityId,
    pub state: CapabilityState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PackageKind {
    SystemImage,
    Platform,
    BuildTools,
    Emulator,
    PlatformTools,
    CommandLineTools,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PackageId {
    pub kind: PackageKind,
    pub api: Option<String>,
    pub tag: Option<String>,
    pub abi: Option<String>,
    pub qualifier: Option<String>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Package {
    pub id: PackageId,
    pub revision: StringField,
    pub installed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PackageFilter {
    pub kind: Option<PackageKind>,
    pub api: Option<String>,
    pub tag: Option<String>,
    pub abi: Option<String>,
    pub all_abis: bool,
}

#[uniffi::export]
pub fn default_package_filter() -> PackageFilter {
    PackageFilter::from(core::PackageFilter::default())
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ToolStatus {
    pub name: String,
    pub path: Option<String>,
    pub version: StringField,
    pub state: ToolState,
    pub source: Option<ToolSource>,
    pub package: Option<Package>,
    pub reasons: Vec<Reason>,
    pub diagnostic: Option<Diagnostic>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct IncompletePlan {
    pub operation_id: String,
    pub owner_pid: u32,
    pub plan_id: String,
    pub kind: PlanKind,
    pub completed_steps: Vec<String>,
    pub json: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CorruptedDeviceCode {
    InvalidIndex,
    MissingPath,
    MissingDirectory,
    UnreadableConfig,
    Unknown,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct CorruptedDevice {
    pub id: String,
    pub ini_path: String,
    pub avd_path: StringField,
    pub code: CorruptedDeviceCode,
    pub message: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct EnvironmentSnapshot {
    pub host: Host,
    pub acceleration: AccelerationStatus,
    pub paths: PlatformPaths,
    pub sdk_root_source: ValueSource,
    pub environment: Vec<EnvironmentValue>,
    pub tools: Vec<ToolStatus>,
    pub legacy_tools: Vec<ToolStatus>,
    pub installed_packages: Vec<Package>,
    pub incomplete_plans: Vec<IncompletePlan>,
    pub diagnostics_json: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct EnvironmentReport {
    pub snapshot: EnvironmentSnapshot,
    pub capabilities: Vec<Capability>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FormFactor {
    Phone,
    Tablet,
    Foldable,
    Tv,
    Wear,
    Automotive,
    Desktop,
    Xr,
    Unknown,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FormFactorField {
    pub state: FieldState,
    pub value: Option<FormFactor>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct DefaultBootModeField {
    pub state: FieldState,
    pub value: Option<DefaultBootMode>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Device {
    pub id: String,
    pub ini_path: String,
    pub avd_path: String,
    pub display_name: StringField,
    pub profile: StringField,
    pub image: StringField,
    pub target: StringField,
    pub hardware: HardwareConfig,
    pub default_boot: DefaultBootModeField,
    pub size_bytes: U64Field,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Profile {
    pub id: String,
    pub display_name: StringField,
    pub oem: StringField,
    pub tag: StringField,
    pub form_factor: FormFactorField,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct EmulatorLogs {
    pub id: String,
    pub stdout_path: StringField,
    pub stderr_path: StringField,
    pub stdout_tail: StringField,
    pub stderr_tail: StringField,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct RunningInstance {
    pub id: String,
    pub serial: StringField,
    pub pid: U32Field,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Snapshot {
    pub id: String,
    pub size_bytes: U64Field,
}

#[derive(Debug, Clone, Copy, uniffi::Enum)]
pub enum BootStatus {
    Offline,
    Booting,
    Ready,
    Stuck,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ScreenOrientation {
    Portrait,
    Landscape,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum GpuMode {
    Auto,
    Host,
    Software,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DefaultBootMode {
    Quick,
    Cold,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct HardwareConfig {
    pub ram_mib: Option<u32>,
    pub cpu_count: Option<u32>,
    pub screen_width: Option<u32>,
    pub screen_height: Option<u32>,
    pub screen_density: Option<u32>,
    pub orientation: Option<ScreenOrientation>,
    pub storage_mib: Option<u32>,
    pub sdcard_mib: Option<u32>,
    pub vm_heap_mib: Option<u32>,
    pub gpu_mode: Option<GpuMode>,
    pub device_frame: Option<bool>,
}

#[uniffi::export]
pub fn default_hardware_config() -> HardwareConfig {
    HardwareConfig {
        ram_mib: None,
        cpu_count: None,
        screen_width: None,
        screen_height: None,
        screen_density: None,
        orientation: None,
        storage_mib: None,
        sdcard_mib: None,
        vm_heap_mib: None,
        gpu_mode: None,
        device_frame: None,
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct CreateDeviceDraft {
    pub id: String,
    pub profile: String,
    pub image: PackageId,
    pub display_name: Option<String>,
    pub hardware: HardwareConfig,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct EditDeviceDraft {
    pub id: String,
    pub display_name: Option<String>,
    pub hardware: HardwareConfig,
    pub default_boot: Option<DefaultBootMode>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct MoveDeviceDraft {
    pub id: String,
    pub new_id: Option<String>,
    pub target_directory: Option<String>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct DuplicateDeviceDraft {
    pub source_id: String,
    pub target_id: String,
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct StartOptions {
    #[uniffi(default = false)]
    pub cold: bool,
    #[uniffi(default = false)]
    pub no_snapshot_save: bool,
    #[uniffi(default = None)]
    pub snapshot: Option<String>,
    #[uniffi(default = false)]
    pub wipe_data: bool,
    #[uniffi(default = false)]
    pub headless: bool,
    #[uniffi(default = false)]
    pub multi_instance: bool,
}

#[uniffi::export]
pub fn default_start_options() -> StartOptions {
    StartOptions::from(core::StartOptions::default())
}

#[derive(Debug, Clone, Copy, uniffi::Enum)]
pub enum PlanKind {
    CreateDevice,
    EditDevice,
    MoveDevice,
    DuplicateDevice,
    Unknown,
}

#[derive(Debug, Clone, Copy, uniffi::Enum)]
pub enum PlanStepKind {
    ToolCall,
    FileRewrite,
    CallerCustom,
    Unknown,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct PlanStep {
    pub id: String,
    pub kind: PlanStepKind,
    pub description: String,
    pub compensation: Option<String>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Plan {
    pub id: String,
    pub kind: PlanKind,
    pub steps: Vec<PlanStep>,
    pub json: String,
}

#[uniffi::export]
pub fn append_custom_step(
    plan: Plan,
    id: String,
    description: String,
) -> Result<Plan, BindingError> {
    let core_plan: core::Plan = serde_json::from_str(&plan.json)
        .map_err(|error| BindingError::InvalidInput(format!("invalid serialized plan: {error}")))?;
    Ok(Plan::from(core_plan.with_custom_step(id, description)))
}

#[uniffi::export(with_foreign)]
pub trait CustomStepHandler: Send + Sync {
    fn run_step(&self, step: PlanStep) -> Result<(), BindingError>;
}

#[derive(Debug, Clone, Copy, uniffi::Enum)]
pub enum LogStream {
    Stdout,
    Stderr,
}

#[derive(Debug, Clone, uniffi::Enum)]
pub enum Event {
    StepStarted {
        step: String,
        message: String,
    },
    StepFinished {
        step: String,
        message: String,
    },
    CompensationStarted {
        step: String,
        message: String,
    },
    CompensationFinished {
        step: String,
        succeeded: bool,
        message: String,
    },
    Progress {
        ratio: Option<f64>,
    },
    Log {
        stream: LogStream,
        line: String,
    },
    Warning {
        message: String,
    },
    Unknown {
        json: String,
    },
}

#[derive(Debug, Clone, uniffi::Enum)]
pub enum OperationResult {
    PackageInstalled { package: PackageId },
    PackageRemoved { package: PackageId },
    PackagesUpdated { package: Option<PackageId> },
    DeviceDeleted { id: String },
    DeviceStarted { instance: RunningInstance },
    DeviceStopped { id: String },
    DevicesStopped { ids: Vec<String> },
    PlanCompleted { plan_id: String },
    PlansRecovered { operation_ids: Vec<String> },
    SnapshotSaved { id: String, snapshot: String },
    SnapshotLoaded { id: String, snapshot: String },
    SnapshotDeleted { id: String, snapshot: String },
    Unknown { json: String },
}

#[derive(Debug, Clone, Copy, uniffi::Enum)]
pub enum LicenseAcceptance {
    Never,
    Allow,
}

#[derive(Debug, Clone, Copy, uniffi::Enum)]
pub enum AndroidCliMetrics {
    Inherit,
    NoMetrics,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Policy {
    pub implicit_install: bool,
    pub explicit_install: bool,
    pub license_acceptance: LicenseAcceptance,
    pub file_operations: bool,
    pub android_cli_metrics: AndroidCliMetrics,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct KitConfig {
    pub sdk_root: Option<String>,
    pub policy: Policy,
    pub tool_preference: Vec<String>,
    pub command_timeout_seconds: Option<u64>,
    #[uniffi(default = None)]
    pub boot_timeout_seconds: Option<u64>,
    #[uniffi(default = None)]
    pub stop_timeout_seconds: Option<u64>,
    #[uniffi(default = None)]
    pub snapshot_timeout_seconds: Option<u64>,
    #[uniffi(default = None)]
    pub package_timeout_seconds: Option<u64>,
    pub backup_dir: Option<String>,
}

#[uniffi::export]
pub fn default_kit_config() -> KitConfig {
    KitConfig::from(core::KitConfig::default())
}

#[derive(uniffi::Object)]
pub struct Kit {
    inner: core::Kit,
}

#[uniffi::export(async_runtime = "tokio")]
impl Kit {
    #[uniffi::constructor]
    pub fn new(config: KitConfig) -> Result<Arc<Self>, BindingError> {
        Ok(Arc::new(Self {
            inner: core::Kit::new(config.try_into()?).map_err(BindingError::from)?,
        }))
    }

    pub async fn environment(&self) -> Result<EnvironmentReport, BindingError> {
        self.inner
            .environment()
            .await
            .map(EnvironmentReport::from)
            .map_err(BindingError::from)
    }

    pub async fn capabilities(&self) -> Result<Vec<Capability>, BindingError> {
        self.inner
            .capabilities()
            .await
            .map(|values| values.into_iter().map(Capability::from).collect())
            .map_err(BindingError::from)
    }

    pub async fn refresh(&self) -> Result<EnvironmentReport, BindingError> {
        self.inner
            .refresh()
            .await
            .map(EnvironmentReport::from)
            .map_err(BindingError::from)
    }

    pub async fn list_installed(&self) -> Result<Vec<Package>, BindingError> {
        self.inner
            .list_installed()
            .await
            .map(|values| values.into_iter().map(Package::from).collect())
            .map_err(BindingError::from)
    }

    pub async fn list_available(
        &self,
        filter: PackageFilter,
    ) -> Result<Vec<Package>, BindingError> {
        self.inner
            .list_available(filter.into())
            .await
            .map(|values| values.into_iter().map(Package::from).collect())
            .map_err(BindingError::from)
    }

    pub async fn list_devices(&self) -> Result<Vec<Device>, BindingError> {
        self.inner
            .list_devices()
            .await
            .map(|values| values.into_iter().map(Device::from).collect())
            .map_err(BindingError::from)
    }

    pub async fn list_corrupted_devices(&self) -> Result<Vec<CorruptedDevice>, BindingError> {
        self.inner
            .list_corrupted_devices()
            .await
            .map(|values| values.into_iter().map(CorruptedDevice::from).collect())
            .map_err(BindingError::from)
    }

    pub async fn get_device(&self, id: String) -> Result<Device, BindingError> {
        let id = core::AvdId::new(id).map_err(core::Error::from)?;
        self.inner
            .get_device(&id)
            .await
            .map(Device::from)
            .map_err(BindingError::from)
    }

    pub async fn profiles(&self) -> Result<Vec<Profile>, BindingError> {
        self.inner
            .profiles()
            .await
            .map(|values| values.into_iter().map(Profile::from).collect())
            .map_err(BindingError::from)
    }

    pub fn plan_create(&self, draft: CreateDeviceDraft) -> Result<Plan, BindingError> {
        self.inner
            .plan_create(draft.try_into()?)
            .map(Plan::from)
            .map_err(BindingError::from)
    }

    pub fn plan_edit(&self, draft: EditDeviceDraft) -> Result<Plan, BindingError> {
        self.inner
            .plan_edit(draft.try_into()?)
            .map(Plan::from)
            .map_err(BindingError::from)
    }

    pub fn plan_move(&self, draft: MoveDeviceDraft) -> Result<Plan, BindingError> {
        self.inner
            .plan_move(draft.try_into()?)
            .map(Plan::from)
            .map_err(BindingError::from)
    }

    pub fn plan_duplicate(&self, draft: DuplicateDeviceDraft) -> Result<Plan, BindingError> {
        self.inner
            .plan_duplicate(draft.try_into()?)
            .map(Plan::from)
            .map_err(BindingError::from)
    }

    pub async fn execute_plan(&self, plan: Plan) -> Result<Arc<Operation>, BindingError> {
        let plan = serde_json::from_str(&plan.json).map_err(|error| {
            BindingError::InvalidInput(format!("invalid serialized plan: {error}"))
        })?;
        Ok(Operation::new(self.inner.execute_plan(plan)))
    }

    pub async fn execute_plan_with_custom_steps(
        &self,
        plan: Plan,
        handler: Arc<dyn CustomStepHandler>,
    ) -> Result<Arc<Operation>, BindingError> {
        let plan = serde_json::from_str(&plan.json).map_err(|error| {
            BindingError::InvalidInput(format!("invalid serialized plan: {error}"))
        })?;
        let runner: core::CustomStepRunner = Arc::new(move |step| {
            handler
                .run_step(PlanStep::from(step.clone()))
                .map_err(core::Error::from)
        });
        Ok(Operation::new(
            self.inner.execute_plan_with_custom_steps(plan, runner),
        ))
    }

    pub async fn recover_incomplete_plans(&self) -> Arc<Operation> {
        Operation::new(self.inner.recover_incomplete_plans())
    }

    pub async fn install(&self, package: PackageId) -> Arc<Operation> {
        Operation::new(self.inner.install(package.into()))
    }

    pub async fn remove(&self, package: PackageId) -> Arc<Operation> {
        Operation::new(self.inner.remove(package.into()))
    }

    pub async fn update(&self, package: Option<PackageId>) -> Arc<Operation> {
        Operation::new(self.inner.update(package.map(core::PackageId::from)))
    }

    pub async fn delete_device(&self, id: String) -> Result<Arc<Operation>, BindingError> {
        let id = core::AvdId::new(id).map_err(core::Error::from)?;
        Ok(Operation::new(self.inner.delete_device(id)))
    }

    pub async fn running(&self) -> Result<Vec<RunningInstance>, BindingError> {
        self.inner
            .running()
            .await
            .map(|values| values.into_iter().map(RunningInstance::from).collect())
            .map_err(BindingError::from)
    }

    pub async fn boot_status(&self, id: String) -> Result<BootStatus, BindingError> {
        let id = core::AvdId::new(id).map_err(core::Error::from)?;
        self.inner
            .boot_status(&id)
            .await
            .map(BootStatus::from)
            .map_err(BindingError::from)
    }

    pub async fn start(
        &self,
        id: String,
        options: StartOptions,
    ) -> Result<Arc<Operation>, BindingError> {
        let id = core::AvdId::new(id).map_err(core::Error::from)?;
        let options = options.try_into()?;
        Ok(Operation::new(self.inner.start(id, options)))
    }

    pub async fn stop(&self, id: String) -> Result<Arc<Operation>, BindingError> {
        let id = core::AvdId::new(id).map_err(core::Error::from)?;
        Ok(Operation::new(self.inner.stop(id)))
    }

    pub async fn stop_all(&self) -> Result<Arc<Operation>, BindingError> {
        Ok(Operation::new(self.inner.stop_all()))
    }

    pub async fn emulator_logs(
        &self,
        id: String,
        tail_lines: Option<u32>,
    ) -> Result<EmulatorLogs, BindingError> {
        let id = core::AvdId::new(id).map_err(core::Error::from)?;
        self.inner
            .emulator_logs(&id, tail_lines)
            .await
            .map(EmulatorLogs::from)
            .map_err(BindingError::from)
    }

    pub async fn list_snapshots(&self, id: String) -> Result<Vec<Snapshot>, BindingError> {
        let id = core::AvdId::new(id).map_err(core::Error::from)?;
        self.inner
            .list_snapshots(&id)
            .await
            .map(|values| values.into_iter().map(Snapshot::from).collect())
            .map_err(BindingError::from)
    }

    pub async fn save_snapshot(
        &self,
        id: String,
        snapshot: String,
    ) -> Result<Arc<Operation>, BindingError> {
        let id = core::AvdId::new(id).map_err(core::Error::from)?;
        let snapshot = core::SnapshotId::new(snapshot).map_err(core::Error::from)?;
        Ok(Operation::new(self.inner.save_snapshot(id, snapshot)))
    }

    pub async fn load_snapshot(
        &self,
        id: String,
        snapshot: String,
    ) -> Result<Arc<Operation>, BindingError> {
        let id = core::AvdId::new(id).map_err(core::Error::from)?;
        let snapshot = core::SnapshotId::new(snapshot).map_err(core::Error::from)?;
        Ok(Operation::new(self.inner.load_snapshot(id, snapshot)))
    }

    pub async fn delete_snapshot(
        &self,
        id: String,
        snapshot: String,
    ) -> Result<Arc<Operation>, BindingError> {
        let id = core::AvdId::new(id).map_err(core::Error::from)?;
        let snapshot = core::SnapshotId::new(snapshot).map_err(core::Error::from)?;
        Ok(Operation::new(self.inner.delete_snapshot(id, snapshot)))
    }
}

#[derive(uniffi::Object)]
pub struct Operation {
    inner: core::Operation,
}

impl Operation {
    fn new(inner: core::Operation) -> Arc<Self> {
        Arc::new(Self { inner })
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl Operation {
    pub async fn next_event(&self) -> Option<Event> {
        self.inner.next_event().await.map(Event::from)
    }

    pub fn cancel(&self) {
        self.inner.cancel();
    }

    pub async fn result(&self) -> Result<OperationResult, BindingError> {
        self.inner
            .result()
            .await
            .map(OperationResult::from)
            .map_err(BindingError::from)
    }
}

impl From<core::ErrorCode> for ErrorCode {
    fn from(value: core::ErrorCode) -> Self {
        match value {
            core::ErrorCode::ToolNotFound => Self::ToolNotFound,
            core::ErrorCode::CapabilityUnavailable => Self::CapabilityUnavailable,
            core::ErrorCode::PreconditionFailed => Self::PreconditionFailed,
            core::ErrorCode::DeviceRunning => Self::DeviceRunning,
            core::ErrorCode::DeviceNotFound => Self::DeviceNotFound,
            core::ErrorCode::NameConflict => Self::NameConflict,
            core::ErrorCode::PackageNotFound => Self::PackageNotFound,
            core::ErrorCode::LaunchFailed => Self::LaunchFailed,
            core::ErrorCode::ToolOutputUnrecognized => Self::ToolOutputUnrecognized,
            core::ErrorCode::Timeout => Self::Timeout,
            core::ErrorCode::Cancelled => Self::Cancelled,
            core::ErrorCode::PlatformNotSupported => Self::PlatformNotSupported,
            core::ErrorCode::InvalidInput => Self::InvalidInput,
            _ => Self::Internal,
        }
    }
}

impl From<core::Error> for BindingError {
    fn from(value: core::Error) -> Self {
        let details = serde_json::to_string(&value).unwrap_or_else(|_| value.message.clone());
        match value.code {
            core::ErrorCode::ToolNotFound => Self::ToolNotFound(details),
            core::ErrorCode::CapabilityUnavailable => Self::CapabilityUnavailable(details),
            core::ErrorCode::PreconditionFailed => Self::PreconditionFailed(details),
            core::ErrorCode::DeviceRunning => Self::DeviceRunning(details),
            core::ErrorCode::DeviceNotFound => Self::DeviceNotFound(details),
            core::ErrorCode::NameConflict => Self::NameConflict(details),
            core::ErrorCode::PackageNotFound => Self::PackageNotFound(details),
            core::ErrorCode::LaunchFailed => Self::LaunchFailed(details),
            core::ErrorCode::ToolOutputUnrecognized => Self::ToolOutputUnrecognized(details),
            core::ErrorCode::Timeout => Self::Timeout(details),
            core::ErrorCode::Cancelled => Self::Cancelled(details),
            core::ErrorCode::PlatformNotSupported => Self::PlatformNotSupported(details),
            core::ErrorCode::InvalidInput => Self::InvalidInput(details),
            _ => Self::Internal(details),
        }
    }
}

impl From<core::Error> for ErrorRecord {
    fn from(value: core::Error) -> Self {
        Self {
            code: value.code.into(),
            message: value.message.clone(),
            details_json: serde_json::to_string(&value).unwrap_or(value.message),
        }
    }
}

fn map_field<T, U>(
    value: core::Field<T>,
    transform: impl FnOnce(T) -> U,
) -> (FieldState, Option<U>) {
    match value {
        core::Field::Present { value } => (FieldState::Present, Some(transform(value))),
        core::Field::Unavailable => (FieldState::Unavailable, None),
        core::Field::Inapplicable => (FieldState::Inapplicable, None),
    }
}

fn string_field<T: ToString>(value: core::Field<T>) -> StringField {
    let (state, value) = map_field(value, |item| item.to_string());
    StringField { state, value }
}

fn u32_field(value: core::Field<u32>) -> U32Field {
    let (state, value) = map_field(value, |item| item);
    U32Field { state, value }
}

fn u64_field(value: core::Field<u64>) -> U64Field {
    let (state, value) = map_field(value, |item| item);
    U64Field { state, value }
}

impl From<core::Platform> for Platform {
    fn from(value: core::Platform) -> Self {
        match value {
            core::Platform::MacOs => Self::MacOs,
            core::Platform::Linux => Self::Linux,
            _ => Self::Unsupported,
        }
    }
}

impl From<core::CpuArchitecture> for CpuArchitecture {
    fn from(value: core::CpuArchitecture) -> Self {
        match value {
            core::CpuArchitecture::Arm64 => Self::Arm64,
            core::CpuArchitecture::X86_64 => Self::X86_64,
            _ => Self::Other,
        }
    }
}

impl From<core::Host> for Host {
    fn from(value: core::Host) -> Self {
        Self {
            platform: value.platform.into(),
            architecture: value.architecture.into(),
            android_abi: string_field(value.android_abi),
            supported: value.supported,
        }
    }
}

impl From<core::AccelerationBackend> for AccelerationBackend {
    fn from(value: core::AccelerationBackend) -> Self {
        match value {
            core::AccelerationBackend::Hvf => Self::Hvf,
            core::AccelerationBackend::Kvm => Self::Kvm,
            _ => Self::Unknown,
        }
    }
}

impl From<core::AccelerationStatus> for AccelerationStatus {
    fn from(value: core::AccelerationStatus) -> Self {
        Self {
            backend: value.backend.map(AccelerationBackend::from),
            available: value.available,
            reasons: value.reasons.into_iter().map(Reason::from).collect(),
        }
    }
}

impl From<core::PlatformPaths> for PlatformPaths {
    fn from(value: core::PlatformPaths) -> Self {
        Self {
            sdk_root: value.sdk_root.to_string_lossy().into_owned(),
            user_root: value.user_root.to_string_lossy().into_owned(),
            avd_root: value.avd_root.to_string_lossy().into_owned(),
            runtime_root: value.runtime_root.to_string_lossy().into_owned(),
            data_root: value.data_root.to_string_lossy().into_owned(),
        }
    }
}

impl From<core::ValueSource> for ValueSource {
    fn from(value: core::ValueSource) -> Self {
        match value {
            core::ValueSource::CallerOverride => Self::CallerOverride,
            core::ValueSource::ProcessEnvironment => Self::ProcessEnvironment,
            core::ValueSource::LoginShell => Self::LoginShell,
            core::ValueSource::AndroidCli => Self::AndroidCli,
            core::ValueSource::PlatformDefault => Self::PlatformDefault,
        }
    }
}

impl From<core::EnvironmentValue> for EnvironmentValue {
    fn from(value: core::EnvironmentValue) -> Self {
        Self {
            name: value.name,
            value: value.value,
            source: value.source.into(),
        }
    }
}

impl From<core::ToolState> for ToolState {
    fn from(value: core::ToolState) -> Self {
        match value {
            core::ToolState::Missing => Self::Missing,
            core::ToolState::Available => Self::Available,
            core::ToolState::Unavailable => Self::Unavailable,
            core::ToolState::ReportOnly => Self::ReportOnly,
        }
    }
}

impl From<core::ToolSource> for ToolSource {
    fn from(value: core::ToolSource) -> Self {
        match value {
            core::ToolSource::SearchPath => Self::SearchPath,
            core::ToolSource::SdkPackage => Self::SdkPackage,
            core::ToolSource::LegacyToolsBin => Self::LegacyToolsBin,
        }
    }
}

impl From<core::Diagnostic> for Diagnostic {
    fn from(value: core::Diagnostic) -> Self {
        Self {
            command: value.command,
            stdout: value.stdout,
            stderr: value.stderr,
            exit_status: value.exit_status,
        }
    }
}

impl From<core::CapabilityId> for CapabilityId {
    fn from(value: core::CapabilityId) -> Self {
        use core::CapabilityId as Id;
        match value {
            Id::Environment => Self::Environment,
            Id::Capabilities => Self::Capabilities,
            Id::Refresh => Self::Refresh,
            Id::PackagesListInstalled => Self::PackagesListInstalled,
            Id::PackagesListAvailable => Self::PackagesListAvailable,
            Id::PackagesInstall => Self::PackagesInstall,
            Id::PackagesRemove => Self::PackagesRemove,
            Id::PackagesUpdate => Self::PackagesUpdate,
            Id::DevicesList => Self::DevicesList,
            Id::DevicesGet => Self::DevicesGet,
            Id::DevicesProfiles => Self::DevicesProfiles,
            Id::DevicesPlanCreate => Self::DevicesPlanCreate,
            Id::DevicesPlanCreateCustomHardware => Self::DevicesPlanCreateCustomHardware,
            Id::DevicesPlanEdit => Self::DevicesPlanEdit,
            Id::DevicesPlanMove => Self::DevicesPlanMove,
            Id::DevicesPlanDuplicate => Self::DevicesPlanDuplicate,
            Id::DevicesDelete => Self::DevicesDelete,
            Id::RuntimeRunning => Self::RuntimeRunning,
            Id::RuntimeBootStatus => Self::RuntimeBootStatus,
            Id::RuntimeStart => Self::RuntimeStart,
            Id::RuntimeStartCustom => Self::RuntimeStartCustom,
            Id::RuntimeStop => Self::RuntimeStop,
            Id::RuntimeStopAll => Self::RuntimeStopAll,
            Id::RuntimeLogs => Self::RuntimeLogs,
            Id::SnapshotsList => Self::SnapshotsList,
            Id::SnapshotsSave => Self::SnapshotsSave,
            Id::SnapshotsLoad => Self::SnapshotsLoad,
            Id::SnapshotsDelete => Self::SnapshotsDelete,
            _ => Self::Unknown,
        }
    }
}

impl From<core::ReasonCode> for ReasonCode {
    fn from(value: core::ReasonCode) -> Self {
        match value {
            core::ReasonCode::NotImplemented => Self::NotImplemented,
            core::ReasonCode::ToolNotFound => Self::ToolNotFound,
            core::ReasonCode::ToolNotReady => Self::ToolNotReady,
            core::ReasonCode::PlatformNotSupported => Self::PlatformNotSupported,
            core::ReasonCode::CapabilityUnavailable => Self::CapabilityUnavailable,
            core::ReasonCode::AccelerationUnavailable => Self::AccelerationUnavailable,
            core::ReasonCode::StaleLock => Self::StaleLock,
            core::ReasonCode::GpuInitializationFailed => Self::GpuInitializationFailed,
            core::ReasonCode::InvalidArguments => Self::InvalidArguments,
            core::ReasonCode::InsufficientDiskSpace => Self::InsufficientDiskSpace,
            _ => Self::Unknown,
        }
    }
}

impl From<core::RemedyKind> for RemedyKind {
    fn from(value: core::RemedyKind) -> Self {
        match value {
            core::RemedyKind::LibraryOperation => Self::LibraryOperation,
            core::RemedyKind::Manual => Self::Manual,
            _ => Self::Unknown,
        }
    }
}

impl From<core::Remedy> for Remedy {
    fn from(value: core::Remedy) -> Self {
        Self {
            message: value.message,
            command: value.command,
            kind: value.kind.into(),
            operation: value.operation.map(CapabilityId::from),
        }
    }
}

impl From<core::Reason> for Reason {
    fn from(value: core::Reason) -> Self {
        Self {
            code: value.code.into(),
            message: value.message,
            remedies: value.remedies.into_iter().map(Remedy::from).collect(),
        }
    }
}

impl From<core::CapabilityState> for CapabilityState {
    fn from(value: core::CapabilityState) -> Self {
        match value {
            core::CapabilityState::Available { implementation } => {
                Self::Available { implementation }
            }
            core::CapabilityState::Unavailable { reasons } => Self::Unavailable {
                reasons: reasons.into_iter().map(Reason::from).collect(),
            },
        }
    }
}

impl From<core::Capability> for Capability {
    fn from(value: core::Capability) -> Self {
        Self {
            id: value.id.into(),
            state: value.state.into(),
        }
    }
}

impl From<core::PackageKind> for PackageKind {
    fn from(value: core::PackageKind) -> Self {
        match value {
            core::PackageKind::SystemImage => Self::SystemImage,
            core::PackageKind::Platform => Self::Platform,
            core::PackageKind::BuildTools => Self::BuildTools,
            core::PackageKind::Emulator => Self::Emulator,
            core::PackageKind::PlatformTools => Self::PlatformTools,
            core::PackageKind::CommandLineTools => Self::CommandLineTools,
            _ => Self::Other,
        }
    }
}

impl From<PackageKind> for core::PackageKind {
    fn from(value: PackageKind) -> Self {
        match value {
            PackageKind::SystemImage => Self::SystemImage,
            PackageKind::Platform => Self::Platform,
            PackageKind::BuildTools => Self::BuildTools,
            PackageKind::Emulator => Self::Emulator,
            PackageKind::PlatformTools => Self::PlatformTools,
            PackageKind::CommandLineTools => Self::CommandLineTools,
            PackageKind::Other => Self::Other,
        }
    }
}

impl From<core::PackageId> for PackageId {
    fn from(value: core::PackageId) -> Self {
        Self {
            kind: value.kind.into(),
            api: value.api,
            tag: value.tag,
            abi: value.abi,
            qualifier: value.qualifier,
        }
    }
}

impl From<PackageId> for core::PackageId {
    fn from(value: PackageId) -> Self {
        Self {
            kind: value.kind.into(),
            api: value.api,
            tag: value.tag,
            abi: value.abi,
            qualifier: value.qualifier,
        }
    }
}

impl From<core::Package> for Package {
    fn from(value: core::Package) -> Self {
        Self {
            id: value.id.into(),
            revision: string_field(value.revision),
            installed: value.installed,
        }
    }
}

impl From<core::PackageFilter> for PackageFilter {
    fn from(value: core::PackageFilter) -> Self {
        Self {
            kind: value.kind.map(PackageKind::from),
            api: value.api,
            tag: value.tag,
            abi: value.abi,
            all_abis: value.all_abis,
        }
    }
}

impl From<PackageFilter> for core::PackageFilter {
    fn from(value: PackageFilter) -> Self {
        Self {
            kind: value.kind.map(core::PackageKind::from),
            api: value.api,
            tag: value.tag,
            abi: value.abi,
            all_abis: value.all_abis,
        }
    }
}

impl From<core::ToolStatus> for ToolStatus {
    fn from(value: core::ToolStatus) -> Self {
        Self {
            name: value.name,
            path: value.path.map(|path| path.to_string_lossy().into_owned()),
            version: string_field(value.version),
            state: value.state.into(),
            source: value.source.map(ToolSource::from),
            package: value.package.map(Package::from),
            reasons: value.reasons.into_iter().map(Reason::from).collect(),
            diagnostic: value.diagnostic.map(Diagnostic::from),
        }
    }
}

impl From<core::IncompletePlan> for IncompletePlan {
    fn from(value: core::IncompletePlan) -> Self {
        let json = serde_json::to_string(&value).expect("public incomplete plan must serialize");
        Self {
            operation_id: value.operation_id,
            owner_pid: value.owner_pid,
            plan_id: value.plan_id,
            kind: value.kind.into(),
            completed_steps: value.completed_steps,
            json,
        }
    }
}

impl From<core::EnvironmentSnapshot> for EnvironmentSnapshot {
    fn from(value: core::EnvironmentSnapshot) -> Self {
        let diagnostics_json =
            serde_json::to_string(&value.diagnostics).unwrap_or_else(|_| "[]".into());
        Self {
            host: value.host.into(),
            acceleration: value.acceleration.into(),
            paths: value.paths.into(),
            sdk_root_source: value.sdk_root_source.into(),
            environment: value
                .environment
                .into_iter()
                .map(EnvironmentValue::from)
                .collect(),
            tools: value.tools.into_iter().map(ToolStatus::from).collect(),
            legacy_tools: value
                .legacy_tools
                .into_iter()
                .map(ToolStatus::from)
                .collect(),
            installed_packages: value
                .installed_packages
                .into_iter()
                .map(Package::from)
                .collect(),
            incomplete_plans: value
                .incomplete_plans
                .into_iter()
                .map(IncompletePlan::from)
                .collect(),
            diagnostics_json,
        }
    }
}

fn path_field(value: core::Field<PathBuf>) -> StringField {
    let (state, value) = map_field(value, |path| path.to_string_lossy().into_owned());
    StringField { state, value }
}

impl From<core::CorruptedDeviceCode> for CorruptedDeviceCode {
    fn from(value: core::CorruptedDeviceCode) -> Self {
        match value {
            core::CorruptedDeviceCode::InvalidIndex => Self::InvalidIndex,
            core::CorruptedDeviceCode::MissingPath => Self::MissingPath,
            core::CorruptedDeviceCode::MissingDirectory => Self::MissingDirectory,
            core::CorruptedDeviceCode::UnreadableConfig => Self::UnreadableConfig,
            _ => Self::Unknown,
        }
    }
}

impl From<core::CorruptedDevice> for CorruptedDevice {
    fn from(value: core::CorruptedDevice) -> Self {
        Self {
            id: value.id.to_string(),
            ini_path: value.ini_path.to_string_lossy().into_owned(),
            avd_path: path_field(value.avd_path),
            code: value.code.into(),
            message: value.message,
        }
    }
}

impl From<core::FormFactor> for FormFactor {
    fn from(value: core::FormFactor) -> Self {
        match value {
            core::FormFactor::Phone => Self::Phone,
            core::FormFactor::Tablet => Self::Tablet,
            core::FormFactor::Foldable => Self::Foldable,
            core::FormFactor::Tv => Self::Tv,
            core::FormFactor::Wear => Self::Wear,
            core::FormFactor::Automotive => Self::Automotive,
            core::FormFactor::Desktop => Self::Desktop,
            core::FormFactor::Xr => Self::Xr,
            _ => Self::Unknown,
        }
    }
}

fn form_factor_field(value: core::Field<core::FormFactor>) -> FormFactorField {
    let (state, value) = map_field(value, FormFactor::from);
    FormFactorField { state, value }
}

fn default_boot_field(value: core::Field<core::DefaultBootMode>) -> DefaultBootModeField {
    let (state, value) = map_field(value, |mode| match mode {
        core::DefaultBootMode::Quick => Some(DefaultBootMode::Quick),
        core::DefaultBootMode::Cold => Some(DefaultBootMode::Cold),
        _ => None,
    });
    match (state, value.flatten()) {
        (FieldState::Present, Some(value)) => DefaultBootModeField {
            state: FieldState::Present,
            value: Some(value),
        },
        (FieldState::Inapplicable, _) => DefaultBootModeField {
            state: FieldState::Inapplicable,
            value: None,
        },
        _ => DefaultBootModeField {
            state: FieldState::Unavailable,
            value: None,
        },
    }
}

impl From<core::EnvironmentReport> for EnvironmentReport {
    fn from(value: core::EnvironmentReport) -> Self {
        Self {
            snapshot: value.snapshot.into(),
            capabilities: value
                .capabilities
                .capabilities
                .into_iter()
                .map(Capability::from)
                .collect(),
        }
    }
}

impl From<core::Device> for Device {
    fn from(value: core::Device) -> Self {
        let (image_state, image_value) = map_field(value.image, |id| id.render_semicolon());
        Self {
            id: value.id.to_string(),
            ini_path: value.ini_path.to_string_lossy().into_owned(),
            avd_path: value.avd_path.to_string_lossy().into_owned(),
            display_name: string_field(value.display_name),
            profile: string_field(value.profile),
            image: StringField {
                state: image_state,
                value: image_value,
            },
            target: string_field(value.target),
            hardware: value.hardware.into(),
            default_boot: default_boot_field(value.default_boot),
            size_bytes: u64_field(value.size_bytes),
        }
    }
}

impl From<core::Profile> for Profile {
    fn from(value: core::Profile) -> Self {
        Self {
            id: value.id.to_string(),
            display_name: string_field(value.display_name),
            oem: string_field(value.oem),
            tag: string_field(value.tag),
            form_factor: form_factor_field(value.form_factor),
        }
    }
}

impl From<core::EmulatorLogs> for EmulatorLogs {
    fn from(value: core::EmulatorLogs) -> Self {
        Self {
            id: value.id.to_string(),
            stdout_path: path_field(value.stdout_path),
            stderr_path: path_field(value.stderr_path),
            stdout_tail: string_field(value.stdout_tail),
            stderr_tail: string_field(value.stderr_tail),
        }
    }
}

impl From<core::RunningInstance> for RunningInstance {
    fn from(value: core::RunningInstance) -> Self {
        Self {
            id: value.id.to_string(),
            serial: string_field(value.serial),
            pid: u32_field(value.pid),
        }
    }
}

impl From<core::Snapshot> for Snapshot {
    fn from(value: core::Snapshot) -> Self {
        Self {
            id: value.id.to_string(),
            size_bytes: u64_field(value.size_bytes),
        }
    }
}

impl From<core::BootStatus> for BootStatus {
    fn from(value: core::BootStatus) -> Self {
        match value {
            core::BootStatus::Offline => Self::Offline,
            core::BootStatus::Booting => Self::Booting,
            core::BootStatus::Ready => Self::Ready,
            core::BootStatus::Stuck => Self::Stuck,
            _ => Self::Unknown,
        }
    }
}

impl From<ScreenOrientation> for core::ScreenOrientation {
    fn from(value: ScreenOrientation) -> Self {
        match value {
            ScreenOrientation::Portrait => Self::Portrait,
            ScreenOrientation::Landscape => Self::Landscape,
        }
    }
}

impl From<GpuMode> for core::GpuMode {
    fn from(value: GpuMode) -> Self {
        match value {
            GpuMode::Auto => Self::Auto,
            GpuMode::Host => Self::Host,
            GpuMode::Software => Self::Software,
            GpuMode::Off => Self::Off,
        }
    }
}

impl From<DefaultBootMode> for core::DefaultBootMode {
    fn from(value: DefaultBootMode) -> Self {
        match value {
            DefaultBootMode::Quick => Self::Quick,
            DefaultBootMode::Cold => Self::Cold,
        }
    }
}

impl From<core::HardwareConfig> for HardwareConfig {
    fn from(value: core::HardwareConfig) -> Self {
        let orientation = match value.orientation {
            Some(core::ScreenOrientation::Portrait) => Some(ScreenOrientation::Portrait),
            Some(core::ScreenOrientation::Landscape) => Some(ScreenOrientation::Landscape),
            _ => None,
        };
        let gpu_mode = match value.gpu_mode {
            Some(core::GpuMode::Auto) => Some(GpuMode::Auto),
            Some(core::GpuMode::Host) => Some(GpuMode::Host),
            Some(core::GpuMode::Software) => Some(GpuMode::Software),
            Some(core::GpuMode::Off) => Some(GpuMode::Off),
            _ => None,
        };
        Self {
            ram_mib: value.ram_mib,
            cpu_count: value.cpu_count,
            screen_width: value.screen_width,
            screen_height: value.screen_height,
            screen_density: value.screen_density,
            orientation,
            storage_mib: value.storage_mib,
            sdcard_mib: value.sdcard_mib,
            vm_heap_mib: value.vm_heap_mib,
            gpu_mode,
            device_frame: value.device_frame,
        }
    }
}

impl From<HardwareConfig> for core::HardwareConfig {
    fn from(value: HardwareConfig) -> Self {
        Self {
            ram_mib: value.ram_mib,
            cpu_count: value.cpu_count,
            screen_width: value.screen_width,
            screen_height: value.screen_height,
            screen_density: value.screen_density,
            orientation: value.orientation.map(core::ScreenOrientation::from),
            storage_mib: value.storage_mib,
            sdcard_mib: value.sdcard_mib,
            vm_heap_mib: value.vm_heap_mib,
            gpu_mode: value.gpu_mode.map(core::GpuMode::from),
            device_frame: value.device_frame,
        }
    }
}

impl TryFrom<CreateDeviceDraft> for core::CreateDeviceDraft {
    type Error = BindingError;

    fn try_from(value: CreateDeviceDraft) -> Result<Self, Self::Error> {
        Ok(Self {
            id: core::AvdId::new(value.id).map_err(core::Error::from)?,
            profile: core::ProfileId::new(value.profile).map_err(core::Error::from)?,
            image: value.image.into(),
            display_name: value.display_name,
            hardware: value.hardware.into(),
        })
    }
}

impl TryFrom<EditDeviceDraft> for core::EditDeviceDraft {
    type Error = BindingError;

    fn try_from(value: EditDeviceDraft) -> Result<Self, Self::Error> {
        Ok(Self {
            id: core::AvdId::new(value.id).map_err(core::Error::from)?,
            display_name: value.display_name,
            hardware: value.hardware.into(),
            default_boot: value.default_boot.map(core::DefaultBootMode::from),
        })
    }
}

impl TryFrom<MoveDeviceDraft> for core::MoveDeviceDraft {
    type Error = BindingError;

    fn try_from(value: MoveDeviceDraft) -> Result<Self, Self::Error> {
        Ok(Self {
            id: core::AvdId::new(value.id).map_err(core::Error::from)?,
            new_id: value
                .new_id
                .map(core::AvdId::new)
                .transpose()
                .map_err(core::Error::from)?,
            target_directory: value.target_directory.map(PathBuf::from),
        })
    }
}

impl TryFrom<DuplicateDeviceDraft> for core::DuplicateDeviceDraft {
    type Error = BindingError;

    fn try_from(value: DuplicateDeviceDraft) -> Result<Self, Self::Error> {
        Ok(Self {
            source_id: core::AvdId::new(value.source_id).map_err(core::Error::from)?,
            target_id: core::AvdId::new(value.target_id).map_err(core::Error::from)?,
            display_name: value.display_name,
        })
    }
}

impl From<core::StartOptions> for StartOptions {
    fn from(value: core::StartOptions) -> Self {
        Self {
            cold: value.cold,
            no_snapshot_save: value.no_snapshot_save,
            snapshot: value.snapshot.map(|id| id.to_string()),
            wipe_data: value.wipe_data,
            headless: value.headless,
            multi_instance: value.multi_instance,
        }
    }
}

impl TryFrom<StartOptions> for core::StartOptions {
    type Error = BindingError;

    fn try_from(value: StartOptions) -> Result<Self, Self::Error> {
        Ok(Self {
            cold: value.cold,
            no_snapshot_save: value.no_snapshot_save,
            snapshot: value
                .snapshot
                .map(core::SnapshotId::new)
                .transpose()
                .map_err(core::Error::from)?,
            wipe_data: value.wipe_data,
            headless: value.headless,
            multi_instance: value.multi_instance,
        })
    }
}

impl From<core::PlanKind> for PlanKind {
    fn from(value: core::PlanKind) -> Self {
        match value {
            core::PlanKind::CreateDevice => Self::CreateDevice,
            core::PlanKind::EditDevice => Self::EditDevice,
            core::PlanKind::MoveDevice => Self::MoveDevice,
            core::PlanKind::DuplicateDevice => Self::DuplicateDevice,
            _ => Self::Unknown,
        }
    }
}

impl From<core::PlanStepKind> for PlanStepKind {
    fn from(value: core::PlanStepKind) -> Self {
        match value {
            core::PlanStepKind::ToolCall => Self::ToolCall,
            core::PlanStepKind::FileRewrite => Self::FileRewrite,
            core::PlanStepKind::CallerCustom => Self::CallerCustom,
            _ => Self::Unknown,
        }
    }
}

impl From<core::PlanStep> for PlanStep {
    fn from(step: core::PlanStep) -> Self {
        Self {
            id: step.id,
            kind: step.kind.into(),
            description: step.description,
            compensation: step
                .compensation
                .map(|compensation| compensation.description),
        }
    }
}

impl From<core::Plan> for Plan {
    fn from(value: core::Plan) -> Self {
        let json = serde_json::to_string(&value).expect("public plan must serialize");
        Self {
            id: value.id,
            kind: value.kind.into(),
            steps: value.steps.into_iter().map(PlanStep::from).collect(),
            json,
        }
    }
}

impl From<core::LogStream> for LogStream {
    fn from(value: core::LogStream) -> Self {
        match value {
            core::LogStream::Stdout => Self::Stdout,
            core::LogStream::Stderr => Self::Stderr,
        }
    }
}

impl From<core::Event> for Event {
    fn from(value: core::Event) -> Self {
        match value {
            core::Event::StepStarted { step, message } => Self::StepStarted { step, message },
            core::Event::StepFinished { step, message } => Self::StepFinished { step, message },
            core::Event::CompensationStarted { step, message } => {
                Self::CompensationStarted { step, message }
            }
            core::Event::CompensationFinished {
                step,
                succeeded,
                message,
            } => Self::CompensationFinished {
                step,
                succeeded,
                message,
            },
            core::Event::Progress { ratio } => Self::Progress { ratio },
            core::Event::Log { stream, line } => Self::Log {
                stream: stream.into(),
                line,
            },
            core::Event::Warning { message } => Self::Warning { message },
            _ => Self::Unknown {
                json: serde_json::to_string(&value).expect("public events must serialize"),
            },
        }
    }
}

impl From<core::OperationResult> for OperationResult {
    fn from(value: core::OperationResult) -> Self {
        match value {
            core::OperationResult::PackageInstalled { package } => Self::PackageInstalled {
                package: package.into(),
            },
            core::OperationResult::PackageRemoved { package } => Self::PackageRemoved {
                package: package.into(),
            },
            core::OperationResult::PackagesUpdated { package } => Self::PackagesUpdated {
                package: package.map(PackageId::from),
            },
            core::OperationResult::DeviceDeleted { id } => {
                Self::DeviceDeleted { id: id.to_string() }
            }
            core::OperationResult::DeviceStarted { instance } => Self::DeviceStarted {
                instance: instance.into(),
            },
            core::OperationResult::DeviceStopped { id } => {
                Self::DeviceStopped { id: id.to_string() }
            }
            core::OperationResult::DevicesStopped { ids } => Self::DevicesStopped {
                ids: ids.into_iter().map(|id| id.to_string()).collect(),
            },
            core::OperationResult::PlanCompleted { plan_id } => Self::PlanCompleted { plan_id },
            core::OperationResult::PlansRecovered { operation_ids } => {
                Self::PlansRecovered { operation_ids }
            }
            core::OperationResult::SnapshotSaved { id, snapshot } => Self::SnapshotSaved {
                id: id.to_string(),
                snapshot: snapshot.to_string(),
            },
            core::OperationResult::SnapshotLoaded { id, snapshot } => Self::SnapshotLoaded {
                id: id.to_string(),
                snapshot: snapshot.to_string(),
            },
            core::OperationResult::SnapshotDeleted { id, snapshot } => Self::SnapshotDeleted {
                id: id.to_string(),
                snapshot: snapshot.to_string(),
            },
            _ => Self::Unknown {
                json: serde_json::to_string(&value).expect("public results must serialize"),
            },
        }
    }
}

impl From<core::LicenseAcceptance> for LicenseAcceptance {
    fn from(value: core::LicenseAcceptance) -> Self {
        match value {
            core::LicenseAcceptance::Never => Self::Never,
            core::LicenseAcceptance::Allow => Self::Allow,
        }
    }
}

impl From<LicenseAcceptance> for core::LicenseAcceptance {
    fn from(value: LicenseAcceptance) -> Self {
        match value {
            LicenseAcceptance::Never => Self::Never,
            LicenseAcceptance::Allow => Self::Allow,
        }
    }
}

impl From<core::AndroidCliMetrics> for AndroidCliMetrics {
    fn from(value: core::AndroidCliMetrics) -> Self {
        match value {
            core::AndroidCliMetrics::Inherit => Self::Inherit,
            core::AndroidCliMetrics::NoMetrics => Self::NoMetrics,
        }
    }
}

impl From<AndroidCliMetrics> for core::AndroidCliMetrics {
    fn from(value: AndroidCliMetrics) -> Self {
        match value {
            AndroidCliMetrics::Inherit => Self::Inherit,
            AndroidCliMetrics::NoMetrics => Self::NoMetrics,
        }
    }
}

impl From<core::KitConfig> for KitConfig {
    fn from(value: core::KitConfig) -> Self {
        Self {
            sdk_root: value
                .sdk_root
                .map(|path| path.to_string_lossy().into_owned()),
            policy: Policy {
                implicit_install: value.policy.implicit_install,
                explicit_install: value.policy.explicit_install,
                license_acceptance: value.policy.license_acceptance.into(),
                file_operations: value.policy.file_operations,
                android_cli_metrics: value.policy.android_cli_metrics.into(),
            },
            tool_preference: value.tool_preference.entries,
            command_timeout_seconds: value.timeouts.command_seconds,
            boot_timeout_seconds: value.timeouts.boot_seconds,
            stop_timeout_seconds: value.timeouts.stop_seconds,
            snapshot_timeout_seconds: value.timeouts.snapshot_seconds,
            package_timeout_seconds: value.timeouts.package_seconds,
            backup_dir: value
                .backup_dir
                .map(|path| path.to_string_lossy().into_owned()),
        }
    }
}

impl TryFrom<KitConfig> for core::KitConfig {
    type Error = BindingError;

    fn try_from(value: KitConfig) -> Result<Self, Self::Error> {
        Ok(Self {
            sdk_root: value.sdk_root.map(PathBuf::from),
            policy: core::Policy {
                implicit_install: value.policy.implicit_install,
                explicit_install: value.policy.explicit_install,
                license_acceptance: value.policy.license_acceptance.into(),
                file_operations: value.policy.file_operations,
                android_cli_metrics: value.policy.android_cli_metrics.into(),
            },
            tool_preference: core::ToolPreference {
                entries: value.tool_preference,
            },
            timeouts: core::Timeouts {
                command_seconds: value.command_timeout_seconds,
                boot_seconds: value.boot_timeout_seconds,
                stop_seconds: value.stop_timeout_seconds,
                snapshot_seconds: value.snapshot_timeout_seconds,
                package_seconds: value.package_timeout_seconds,
            },
            backup_dir: value.backup_dir.map(PathBuf::from),
        })
    }
}

impl From<BindingError> for core::Error {
    fn from(value: BindingError) -> Self {
        use core::ErrorCode as Code;
        match value {
            BindingError::ToolNotFound(message) => Self::new(Code::ToolNotFound, message),
            BindingError::CapabilityUnavailable(message) => {
                Self::new(Code::CapabilityUnavailable, message)
            }
            BindingError::PreconditionFailed(message) => {
                Self::new(Code::PreconditionFailed, message)
            }
            BindingError::DeviceRunning(message) => Self::new(Code::DeviceRunning, message),
            BindingError::DeviceNotFound(message) => Self::new(Code::DeviceNotFound, message),
            BindingError::NameConflict(message) => Self::new(Code::NameConflict, message),
            BindingError::PackageNotFound(message) => Self::new(Code::PackageNotFound, message),
            BindingError::LaunchFailed(message) => Self::new(Code::LaunchFailed, message),
            BindingError::ToolOutputUnrecognized(message) => {
                Self::new(Code::ToolOutputUnrecognized, message)
            }
            BindingError::Timeout(message) => Self::new(Code::Timeout, message),
            BindingError::Cancelled(message) => Self::new(Code::Cancelled, message),
            BindingError::PlatformNotSupported(message) => {
                Self::new(Code::PlatformNotSupported, message)
            }
            BindingError::InvalidInput(message) => Self::new(Code::InvalidInput, message),
            BindingError::Internal(message) => Self::new(Code::Internal, message),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn binding_objects_are_thread_safe() {
        assert_send_sync::<Kit>();
        assert_send_sync::<Operation>();
    }

    #[test]
    fn default_configuration_round_trips() {
        let ffi = default_kit_config();
        let core: core::KitConfig = ffi.try_into().unwrap();
        assert_eq!(core, core::KitConfig::default());

        let custom_core = core::KitConfig {
            sdk_root: Some(PathBuf::from("/opt/sdk")),
            policy: core::Policy {
                implicit_install: true,
                explicit_install: false,
                license_acceptance: core::LicenseAcceptance::Allow,
                file_operations: false,
                android_cli_metrics: core::AndroidCliMetrics::NoMetrics,
            },
            tool_preference: core::ToolPreference {
                entries: vec!["android_cli".into(), "avd_files".into()],
            },
            timeouts: core::Timeouts {
                command_seconds: Some(45),
                boot_seconds: Some(180),
                stop_seconds: Some(15),
                snapshot_seconds: Some(120),
                package_seconds: Some(900),
            },
            backup_dir: Some(PathBuf::from("/tmp/backups")),
        };
        let custom_ffi = KitConfig::from(custom_core.clone());
        let round_trip: core::KitConfig = custom_ffi.try_into().unwrap();
        assert_eq!(round_trip, custom_core);

        let reason = Reason::from(core::Reason::with_remedies(
            core::ReasonCode::ToolNotFound,
            "emulator was not found",
            vec![core::Remedy::library_operation(
                "install emulator",
                Some("android sdk install emulator".into()),
                core::CapabilityId::PackagesInstall,
            )],
        ));
        assert_eq!(reason.remedies.len(), 1);
        assert_eq!(reason.remedies[0].kind, RemedyKind::LibraryOperation);
        assert_eq!(
            reason.remedies[0].operation,
            Some(CapabilityId::PackagesInstall)
        );
    }

    #[test]
    fn custom_step_binding_errors_preserve_structured_error_codes() {
        let converted = core::Error::from(BindingError::Cancelled("aborted by caller".into()));
        assert_eq!(converted.code, core::ErrorCode::Cancelled);
        assert_eq!(converted.message, "aborted by caller");
    }

    #[test]
    fn every_current_capability_has_a_foreign_case() {
        for id in core::CapabilityId::ALL {
            assert!(!matches!(CapabilityId::from(*id), CapabilityId::Unknown));
        }
    }

    #[test]
    fn foreign_platform_mapping_covers_supported_and_unsupported_hosts() {
        assert_eq!(Platform::from(core::Platform::MacOs), Platform::MacOs);
        assert_eq!(Platform::from(core::Platform::Linux), Platform::Linux);
        assert_eq!(
            Platform::from(core::Platform::Unsupported),
            Platform::Unsupported
        );
        assert_eq!(
            ReasonCode::from(core::ReasonCode::AccelerationUnavailable),
            ReasonCode::AccelerationUnavailable
        );
        let accel = AccelerationStatus::from(core::AccelerationStatus::available(
            core::AccelerationBackend::Kvm,
        ));
        assert_eq!(accel.backend, Some(AccelerationBackend::Kvm));
        assert!(accel.available);
    }

    #[test]
    fn default_start_options_and_operation_results_round_trip() {
        let options = default_start_options();
        assert_eq!(options, StartOptions::from(core::StartOptions::default()));
        assert!(core::StartOptions::try_from(options).unwrap().is_default());

        let sample_id = core::AvdId::new("avdkit_test_ffi").unwrap();
        let sample_snap = core::SnapshotId::new("ci_ready").unwrap();
        let sample_pkg = core::PackageId::parse("emulator").unwrap();
        let results = [
            core::OperationResult::PackageInstalled {
                package: sample_pkg.clone(),
            },
            core::OperationResult::PackageRemoved {
                package: sample_pkg,
            },
            core::OperationResult::PackagesUpdated { package: None },
            core::OperationResult::DeviceDeleted {
                id: sample_id.clone(),
            },
            core::OperationResult::DeviceStarted {
                instance: core::RunningInstance {
                    id: sample_id.clone(),
                    serial: core::Field::Unavailable,
                    pid: core::Field::Unavailable,
                },
            },
            core::OperationResult::DeviceStopped {
                id: sample_id.clone(),
            },
            core::OperationResult::DevicesStopped {
                ids: vec![sample_id.clone()],
            },
            core::OperationResult::PlanCompleted {
                plan_id: "create:avdkit_test_ffi".into(),
            },
            core::OperationResult::PlansRecovered {
                operation_ids: Vec::new(),
            },
            core::OperationResult::SnapshotSaved {
                id: sample_id.clone(),
                snapshot: sample_snap.clone(),
            },
            core::OperationResult::SnapshotLoaded {
                id: sample_id.clone(),
                snapshot: sample_snap.clone(),
            },
            core::OperationResult::SnapshotDeleted {
                id: sample_id,
                snapshot: sample_snap,
            },
        ];
        for result in results {
            assert!(!matches!(
                OperationResult::from(result),
                OperationResult::Unknown { .. }
            ));
        }
    }

    #[tokio::test]
    async fn operation_exports_events_cancellation_and_result() {
        let operation = Operation::new(core::Operation::not_implemented("ffi probe"));
        assert!(operation.next_event().await.is_none());
        let error = operation.result().await.unwrap_err();
        assert!(matches!(error, BindingError::CapabilityUnavailable(_)));
        operation.cancel();
    }

    #[test]
    fn enriched_device_profile_corrupted_and_logs_map_across_ffi() {
        let dev_id = format!("{}ffi_dev", core::test_avd_prefix());
        let bad_id = format!("{}ffi_bad", core::test_avd_prefix());
        let core_device = core::Device {
            id: core::AvdId::new(&dev_id).unwrap(),
            ini_path: PathBuf::from(format!("/avd/{dev_id}.ini")),
            avd_path: PathBuf::from(format!("/avd/{dev_id}.avd")),
            display_name: core::Field::present("FFI Phone".into()),
            profile: core::Field::present(core::ProfileId::new("pixel_9").unwrap()),
            image: core::Field::present(
                core::PackageId::parse("system-images/android-36/google_apis/arm64-v8a").unwrap(),
            ),
            target: core::Field::present("android-36".into()),
            hardware: core::HardwareConfig {
                ram_mib: Some(4096),
                orientation: Some(core::ScreenOrientation::Landscape),
                gpu_mode: Some(core::GpuMode::Software),
                ..core::HardwareConfig::default()
            },
            default_boot: core::Field::present(core::DefaultBootMode::Cold),
            size_bytes: core::Field::present(2048),
        };
        let ffi_device = Device::from(core_device);
        assert_eq!(ffi_device.ini_path, format!("/avd/{dev_id}.ini"));
        assert_eq!(ffi_device.avd_path, format!("/avd/{dev_id}.avd"));
        assert_eq!(ffi_device.hardware.ram_mib, Some(4096));
        assert_eq!(
            ffi_device.hardware.orientation,
            Some(ScreenOrientation::Landscape)
        );
        assert_eq!(ffi_device.hardware.gpu_mode, Some(GpuMode::Software));
        assert_eq!(ffi_device.default_boot.value, Some(DefaultBootMode::Cold));
        assert_eq!(ffi_device.size_bytes.value, Some(2048));

        let ffi_profile = Profile::from(core::Profile {
            id: core::ProfileId::new("desktop_large").unwrap(),
            display_name: core::Field::present("Large Desktop".into()),
            oem: core::Field::present("Google".into()),
            tag: core::Field::present("android-desktop".into()),
            form_factor: core::Field::present(core::FormFactor::Desktop),
        });
        assert_eq!(ffi_profile.oem.value.as_deref(), Some("Google"));
        assert_eq!(ffi_profile.tag.value.as_deref(), Some("android-desktop"));
        assert_eq!(ffi_profile.form_factor.value, Some(FormFactor::Desktop));

        let ffi_corrupt = CorruptedDevice::from(core::CorruptedDevice {
            id: core::AvdId::new(&bad_id).unwrap(),
            ini_path: PathBuf::from(format!("/avd/{bad_id}.ini")),
            avd_path: core::Field::Unavailable,
            code: core::CorruptedDeviceCode::MissingPath,
            message: "missing path".into(),
        });
        assert_eq!(ffi_corrupt.code, CorruptedDeviceCode::MissingPath);

        let ffi_logs = EmulatorLogs::from(core::EmulatorLogs {
            id: core::AvdId::new(&dev_id).unwrap(),
            stdout_path: core::Field::present(PathBuf::from("/logs/stdout.log")),
            stderr_path: core::Field::Unavailable,
            stdout_tail: core::Field::present("hello".into()),
            stderr_tail: core::Field::Unavailable,
        });
        assert_eq!(
            ffi_logs.stdout_path.value.as_deref(),
            Some("/logs/stdout.log")
        );
        assert_eq!(ffi_logs.stdout_tail.value.as_deref(), Some("hello"));

        for code in [
            core::ReasonCode::StaleLock,
            core::ReasonCode::GpuInitializationFailed,
            core::ReasonCode::InvalidArguments,
            core::ReasonCode::InsufficientDiskSpace,
        ] {
            assert!(!matches!(ReasonCode::from(code), ReasonCode::Unknown));
        }
    }
}
