use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{
    device::{DefaultBootMode, HardwareConfig},
    ids::{AvdId, PackageId, ProfileId, SnapshotId},
};

/// Caller intent used to compile a device-creation plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateDeviceDraft {
    /// Identifier of the new AVD.
    pub id: AvdId,
    /// Device hardware profile.
    pub profile: ProfileId,
    /// Installed system image to use.
    pub image: PackageId,
    /// Optional user-facing name.
    pub display_name: Option<String>,
    /// Hardware overrides.
    pub hardware: HardwareConfig,
}

/// Caller intent used to compile a device-edit plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditDeviceDraft {
    /// Identifier of the existing AVD to edit.
    pub id: AvdId,
    /// Updated user-facing display name.
    pub display_name: Option<String>,
    /// Hardware configuration overrides to apply.
    pub hardware: HardwareConfig,
    /// Updated default boot mode.
    pub default_boot: Option<DefaultBootMode>,
}

/// Caller intent used to compile a device-move or rename plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveDeviceDraft {
    /// Current identifier of the existing AVD.
    pub id: AvdId,
    /// Optional new identifier when renaming the AVD.
    pub new_id: Option<AvdId>,
    /// Optional target directory for the `.avd` data folder.
    pub target_directory: Option<PathBuf>,
}

/// Caller intent used to compile a device-duplication plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateDeviceDraft {
    /// Identifier of the source AVD to clone.
    pub source_id: AvdId,
    /// Identifier of the new cloned AVD.
    pub target_id: AvdId,
    /// Optional user-facing display name for the new AVD.
    pub display_name: Option<String>,
}

/// High-level operation represented by a plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PlanKind {
    /// Create a configured virtual device.
    CreateDevice,
    /// Edit an existing virtual device's configuration.
    EditDevice,
    /// Rename an AVD identifier or relocate its storage directory.
    MoveDevice,
    /// Duplicate an existing virtual device.
    DuplicateDevice,
}

/// Serializable domain input retained so an approved plan can be executed later.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum PlanIntent {
    /// Create a configured virtual device.
    CreateDevice {
        /// Validated creation request.
        draft: CreateDeviceDraft,
    },
    /// Edit an existing virtual device.
    EditDevice {
        /// Validated edit request.
        draft: EditDeviceDraft,
    },
    /// Move or rename an existing virtual device.
    MoveDevice {
        /// Validated move request.
        draft: MoveDeviceDraft,
    },
    /// Duplicate an existing virtual device.
    DuplicateDevice {
        /// Validated duplication request.
        draft: DuplicateDeviceDraft,
    },
}

/// Execution mechanism used by a plan step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PlanStepKind {
    /// Invoke an official command-line tool.
    ToolCall,
    /// Rewrite library-managed metadata files.
    FileRewrite,
    /// Ask the caller to perform a custom action.
    CallerCustom,
}

/// Action that reverses a completed plan step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compensation {
    /// Human-readable description of the reversal.
    pub description: String,
}

/// One ordered unit in a compiled plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanStep {
    /// Stable identifier within the plan.
    pub id: String,
    /// Execution mechanism.
    pub kind: PlanStepKind,
    /// Human-readable action description.
    pub description: String,
    /// Reversal to run if a later step fails.
    pub compensation: Option<Compensation>,
}

/// Serializable, reviewable representation of a composed operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    /// Stable plan identifier.
    pub id: String,
    /// High-level operation.
    pub kind: PlanKind,
    /// Domain input used to recompile private executable steps.
    pub intent: PlanIntent,
    /// Ordered execution steps.
    pub steps: Vec<PlanStep>,
}

impl Plan {
    /// Appends a caller-supplied custom step (`PlanStepKind::CallerCustom`) to the plan.
    pub fn with_custom_step(
        mut self,
        id: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        self.steps.push(PlanStep {
            id: id.into(),
            kind: PlanStepKind::CallerCustom,
            description: description.into(),
            compensation: None,
        });
        self
    }
}

/// Persistent journal entry of an interrupted plan discovered after an unexpected exit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncompletePlan {
    /// Operation identifier that created this journal entry.
    pub operation_id: String,
    /// Process identifier of the process that started execution.
    pub owner_pid: u32,
    /// Plan identifier (`create:<id>`, `edit:<id>`, etc.).
    pub plan_id: String,
    /// High-level plan kind.
    pub kind: PlanKind,
    /// Retained domain intent of the plan.
    pub intent: PlanIntent,
    /// Identifiers of steps that finished before interruption.
    pub completed_steps: Vec<String>,
    /// Optional backup directory recorded by the interrupted operation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_root: Option<PathBuf>,
}

/// Successful final value of a long-running operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum OperationResult {
    /// An SDK package was installed.
    PackageInstalled {
        /// Installed package.
        package: PackageId,
    },
    /// An SDK package was removed.
    PackageRemoved {
        /// Removed package.
        package: PackageId,
    },
    /// One or all installed SDK packages were updated.
    PackagesUpdated {
        /// Specific package requested for update, or `None` when updating all packages.
        package: Option<PackageId>,
    },
    /// An AVD was deleted.
    DeviceDeleted {
        /// Deleted AVD identifier.
        id: AvdId,
    },
    /// An emulator reached the requested startup condition.
    DeviceStarted {
        /// Discovered running instance.
        instance: crate::device::RunningInstance,
    },
    /// An emulator stopped.
    DeviceStopped {
        /// Stopped AVD identifier.
        id: AvdId,
    },
    /// All running emulators were stopped.
    DevicesStopped {
        /// Stopped AVD identifiers.
        ids: Vec<AvdId>,
    },
    /// Every step of a compiled plan completed.
    PlanCompleted {
        /// Completed plan identifier.
        plan_id: String,
    },
    /// Interrupted plan journals were rolled back or cleaned.
    PlansRecovered {
        /// Operation identifiers of the recovered plans.
        operation_ids: Vec<String>,
    },
    /// An emulator snapshot was saved.
    SnapshotSaved {
        /// Target AVD identifier.
        id: AvdId,
        /// Saved snapshot identifier.
        snapshot: SnapshotId,
    },
    /// An emulator snapshot was loaded.
    SnapshotLoaded {
        /// Target AVD identifier.
        id: AvdId,
        /// Loaded snapshot identifier.
        snapshot: SnapshotId,
    },
    /// An emulator snapshot was deleted.
    SnapshotDeleted {
        /// Target AVD identifier.
        id: AvdId,
        /// Deleted snapshot identifier.
        snapshot: SnapshotId,
    },
}
