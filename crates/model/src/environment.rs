use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{
    capability::{Capability, CapabilityId},
    device::Package,
    error::Diagnostic,
    field::Field,
    host::{Host, PlatformPaths},
    ids::Revision,
    plan::IncompletePlan,
    Reason,
};

/// Official Android CLI executable name (`android`).
pub const TOOL_ANDROID: &str = "android";
/// Official Android Debug Bridge executable name (`adb`).
pub const TOOL_ADB: &str = "adb";
/// Official Android emulator executable name (`emulator`).
pub const TOOL_EMULATOR: &str = "emulator";
/// Official SDK package manager executable name (`sdkmanager`).
pub const TOOL_SDKMANAGER: &str = "sdkmanager";
/// Official AVD manager executable name (`avdmanager`).
pub const TOOL_AVDMANAGER: &str = "avdmanager";

/// Origin of a discovered environment value or selected path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueSource {
    /// Explicit caller configuration.
    CallerOverride,
    /// Environment inherited by the current process.
    ProcessEnvironment,
    /// Environment loaded from the platform login shell.
    LoginShell,
    /// Value reported by the Android CLI (`android`).
    AndroidCli,
    /// Platform-specific fallback.
    PlatformDefault,
}

/// One environment value together with its origin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentValue {
    /// Environment variable name or logical value name.
    pub name: String,
    /// Discovered value.
    pub value: String,
    /// Origin of the value.
    pub source: ValueSource,
}

/// How an official executable was discovered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolSource {
    /// Found through the merged executable search path.
    SearchPath,
    /// Found in a package under the selected SDK root.
    SdkPackage,
    /// Found under the deprecated SDK `tools/bin` directory.
    LegacyToolsBin,
}

/// Readiness of a discovered executable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolState {
    /// No executable was found.
    Missing,
    /// The executable is ready for routing.
    Available,
    /// The executable exists but cannot currently be used.
    Unavailable,
    /// The executable belongs to a layout that is only reported.
    ReportOnly,
}

/// Discovery result for one official executable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolStatus {
    /// Platform-specific executable name.
    pub name: String,
    /// Resolved executable path, or `None` when not found.
    pub path: Option<PathBuf>,
    /// Discovered executable or package revision.
    pub version: Field<Revision>,
    /// Current readiness.
    pub state: ToolState,
    /// Discovery mechanism.
    pub source: Option<ToolSource>,
    /// SDK package that supplied the executable, when applicable.
    pub package: Option<Package>,
    /// Structured reasons for an unavailable executable.
    pub reasons: Vec<Reason>,
    /// Optional command output retained for troubleshooting.
    pub diagnostic: Option<Diagnostic>,
}

/// Host hypervisor backend used by the Android emulator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AccelerationBackend {
    /// Apple `Hypervisor.framework` (`kern.hv_support`).
    Hvf,
    /// Linux Kernel-based Virtual Machine (`/dev/kvm`).
    Kvm,
}

/// Readiness of host hardware virtualization acceleration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccelerationStatus {
    /// Hypervisor backend expected on this host, when known.
    pub backend: Option<AccelerationBackend>,
    /// Whether hardware acceleration is ready for emulator execution.
    pub available: bool,
    /// Structured reasons and remedies when `available` is `false`.
    pub reasons: Vec<Reason>,
}

impl AccelerationStatus {
    fn default_unavailable_reason() -> Reason {
        Reason::new(
            crate::ReasonCode::AccelerationUnavailable,
            "hardware virtualization acceleration is unavailable",
        )
    }

    /// Constructs a ready acceleration status for `backend`.
    pub fn available(backend: AccelerationBackend) -> Self {
        Self {
            backend: Some(backend),
            available: true,
            reasons: Vec::new(),
        }
    }

    /// Constructs an unavailable acceleration status, guaranteeing at least one structured reason.
    pub fn unavailable(backend: Option<AccelerationBackend>, reasons: Vec<Reason>) -> Self {
        let reasons = if reasons.is_empty() {
            vec![Self::default_unavailable_reason()]
        } else {
            reasons
        };
        Self {
            backend,
            available: false,
            reasons,
        }
    }

    /// Returns the unmet reasons when acceleration is unavailable, or an empty list when ready.
    pub fn unmet_reasons(&self) -> Vec<Reason> {
        if self.available {
            Vec::new()
        } else if self.reasons.is_empty() {
            vec![Self::default_unavailable_reason()]
        } else {
            self.reasons.clone()
        }
    }
}

/// Category of a non-fatal environment probe diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EnvironmentDiagnosticCode {
    /// Multiple sources supplied different values.
    SourceConflict,
    /// A probe command or filesystem scan failed.
    ProbeFailed,
    /// An interrupted plan journal from an exited process was found.
    IncompletePlan,
}

/// Non-fatal issue found while constructing an environment snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentDiagnostic {
    /// Stable diagnostic category.
    pub code: EnvironmentDiagnosticCode,
    /// Human-readable explanation.
    pub message: String,
    /// Values involved in the diagnostic.
    pub values: Vec<EnvironmentValue>,
}

/// Immutable inputs used to derive a capability matrix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentSnapshot {
    /// Host platform and architecture.
    pub host: Host,
    /// Host hardware virtualization acceleration status.
    pub acceleration: AccelerationStatus,
    /// Selected filesystem roots.
    pub paths: PlatformPaths,
    /// Origin of the selected SDK root.
    pub sdk_root_source: ValueSource,
    /// Environment values considered by discovery.
    pub environment: Vec<EnvironmentValue>,
    /// Discovery state of each relevant executable.
    pub tools: Vec<ToolStatus>,
    /// Deprecated executables that are reported but never routed.
    pub legacy_tools: Vec<ToolStatus>,
    /// SDK packages discovered from `source.properties`.
    pub installed_packages: Vec<Package>,
    /// Interrupted plan journals left behind by exited processes.
    #[serde(default)]
    pub incomplete_plans: Vec<IncompletePlan>,
    /// Non-fatal conflicts and probe failures.
    pub diagnostics: Vec<EnvironmentDiagnostic>,
}

/// Availability of every declared operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityMatrix {
    /// Capability entries in declaration order.
    pub capabilities: Vec<Capability>,
}

impl CapabilityMatrix {
    /// Finds the entry for a capability identifier.
    pub fn capability(&self, id: CapabilityId) -> Option<&Capability> {
        self.capabilities
            .iter()
            .find(|capability| capability.id == id)
    }
}

/// Environment snapshot and capabilities derived from the same probe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentReport {
    /// Discovered host, path, and tool state.
    pub snapshot: EnvironmentSnapshot,
    /// Capabilities derived from `snapshot`.
    pub capabilities: CapabilityMatrix,
}
