//! Serializable public data types shared by every outlet.
//!
//! Enums whose variant set grows with new tools, platforms, or operations are
//! `#[non_exhaustive]`; closed sets such as [`Field`] and [`LogStream`] are not.

#![deny(missing_docs)]

/// Product-name-derived identifiers.
pub mod brand;
/// Capability identifiers, states, reasons, and remedies.
pub mod capability;
/// Caller configuration and policy.
pub mod config;
/// Device, profile, package, and runtime records.
pub mod device;
/// Environment snapshots, tool status, and capability matrices.
pub mod environment;
/// Stable errors and diagnostics.
pub mod error;
/// Events emitted by long-running operations.
pub mod event;
/// Explicit three-state fields.
pub mod field;
/// Host platform, architecture, and paths.
pub mod host;
/// Validated identifiers and revisions.
pub mod ids;
/// Serializable plans and operation results.
pub mod plan;

pub use brand::{environment_prefix, test_avd_prefix, PRODUCT_NAME};
pub use capability::{
    Capability, CapabilityId, CapabilityState, Reason, ReasonCode, Remedy, RemedyKind,
};
pub use config::{
    validate_clean_directory_path, AndroidCliMetrics, ImplementationId, KitConfig,
    LicenseAcceptance, Policy, Timeouts, ToolPreference, KNOWN_IMPLEMENTATIONS,
};
pub use device::{
    BootStatus, CorruptedDevice, CorruptedDeviceCode, DefaultBootMode, Device, EmulatorLogs,
    FormFactor, GpuMode, HardwareConfig, Package, PackageFilter, Profile, RunningInstance,
    ScreenOrientation, Snapshot, StartOptions,
};
pub use environment::{
    AccelerationBackend, AccelerationStatus, CapabilityMatrix, EnvironmentDiagnostic,
    EnvironmentDiagnosticCode, EnvironmentReport, EnvironmentSnapshot, EnvironmentValue,
    ToolSource, ToolState, ToolStatus, ValueSource, TOOL_ADB, TOOL_ANDROID, TOOL_AVDMANAGER,
    TOOL_EMULATOR, TOOL_SDKMANAGER,
};
pub use error::{CompensationResult, Diagnostic, Error, ErrorCode, ModelError};
pub use event::{Event, LogStream};
pub use field::Field;
pub use host::{CpuArchitecture, Host, Platform, PlatformPaths};
pub use ids::{AvdId, PackageId, PackageKind, ProfileId, Revision, Serial, SnapshotId};
pub use plan::{
    Compensation, CreateDeviceDraft, DuplicateDeviceDraft, EditDeviceDraft, IncompletePlan,
    MoveDeviceDraft, OperationResult, Plan, PlanIntent, PlanKind, PlanStep, PlanStepKind,
};
