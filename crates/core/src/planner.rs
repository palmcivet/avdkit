use std::path::{Component, Path};

use model::{
    Compensation, CreateDeviceDraft, DuplicateDeviceDraft, EditDeviceDraft, Error, ErrorCode,
    MoveDeviceDraft, Plan, PlanIntent, PlanKind, PlanStep, PlanStepKind,
};

pub fn compile_create(draft: &CreateDeviceDraft) -> Result<Plan, Error> {
    draft.hardware.validate()?;
    if let Some(display_name) = &draft.display_name {
        validate_display_name(display_name)?;
    }
    let display = draft
        .display_name
        .clone()
        .unwrap_or_else(|| draft.id.as_str().to_owned());
    let mut steps = vec![
        PlanStep {
            id: "create".into(),
            kind: PlanStepKind::ToolCall,
            description: format!("create an AVD from profile {}", draft.profile),
            compensation: Some(Compensation {
                description: "remove the newly created AVD".into(),
            }),
        },
        PlanStep {
            id: "rename".into(),
            kind: PlanStepKind::FileRewrite,
            description: format!("move the AVD to {}", draft.id),
            compensation: None,
        },
        PlanStep {
            id: "image".into(),
            kind: PlanStepKind::FileRewrite,
            description: format!("point the AVD at {}", draft.image.render_semicolon()),
            compensation: None,
        },
        PlanStep {
            id: "display_name".into(),
            kind: PlanStepKind::FileRewrite,
            description: format!("set display name to {display}"),
            compensation: None,
        },
    ];
    if !draft.hardware.is_default() {
        steps.push(PlanStep {
            id: "hardware".into(),
            kind: PlanStepKind::FileRewrite,
            description: "apply custom hardware configuration".into(),
            compensation: None,
        });
    }
    Ok(Plan {
        id: format!("create:{}", draft.id),
        kind: PlanKind::CreateDevice,
        intent: PlanIntent::CreateDevice {
            draft: draft.clone(),
        },
        steps,
    })
}

pub fn compile_edit(draft: &EditDeviceDraft) -> Result<Plan, Error> {
    draft.hardware.validate()?;
    let mut steps = Vec::new();
    if let Some(display_name) = &draft.display_name {
        validate_display_name(display_name)?;
        steps.push(PlanStep {
            id: "display_name".into(),
            kind: PlanStepKind::FileRewrite,
            description: format!("set display name to {display_name}"),
            compensation: None,
        });
    }
    if !draft.hardware.is_default() {
        steps.push(PlanStep {
            id: "hardware".into(),
            kind: PlanStepKind::FileRewrite,
            description: "apply hardware configuration overrides".into(),
            compensation: None,
        });
    }
    if let Some(boot) = draft.default_boot {
        steps.push(PlanStep {
            id: "default_boot".into(),
            kind: PlanStepKind::FileRewrite,
            description: format!("set default boot mode to {}", boot.as_str()),
            compensation: None,
        });
    }
    if steps.is_empty() {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "edit plan requires at least one configuration change",
        ));
    }
    steps[0].compensation = Some(Compensation {
        description: "restore the original AVD configuration".into(),
    });
    Ok(Plan {
        id: format!("edit:{}", draft.id),
        kind: PlanKind::EditDevice,
        intent: PlanIntent::EditDevice {
            draft: draft.clone(),
        },
        steps,
    })
}

pub fn compile_move(draft: &MoveDeviceDraft) -> Result<Plan, Error> {
    if draft.new_id.is_none() && draft.target_directory.is_none() {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "move plan requires a new identifier or target directory",
        ));
    }
    if draft.new_id.as_ref() == Some(&draft.id) {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "new AVD identifier must differ from current identifier",
        ));
    }
    if let Some(target_directory) = &draft.target_directory {
        validate_target_directory(target_directory)?;
    }
    let target_label = draft
        .new_id
        .as_ref()
        .map_or_else(|| draft.id.as_str(), |id| id.as_str());
    Ok(Plan {
        id: format!("move:{}", draft.id),
        kind: PlanKind::MoveDevice,
        intent: PlanIntent::MoveDevice {
            draft: draft.clone(),
        },
        steps: vec![
            PlanStep {
                id: "relocate".into(),
                kind: PlanStepKind::FileRewrite,
                description: format!("relocate AVD {} to {target_label}", draft.id),
                compensation: Some(Compensation {
                    description: "restore the original AVD directory and index".into(),
                }),
            },
            PlanStep {
                id: "metadata".into(),
                kind: PlanStepKind::FileRewrite,
                description: "rewrite AVD index and configuration paths".into(),
                compensation: None,
            },
        ],
    })
}

pub fn compile_duplicate(draft: &DuplicateDeviceDraft) -> Result<Plan, Error> {
    if draft.source_id == draft.target_id {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "duplicate target identifier must differ from source identifier",
        ));
    }
    if let Some(display_name) = &draft.display_name {
        validate_display_name(display_name)?;
    }
    let display = draft
        .display_name
        .as_deref()
        .unwrap_or_else(|| draft.target_id.as_str());
    Ok(Plan {
        id: format!("duplicate:{}->{}", draft.source_id, draft.target_id),
        kind: PlanKind::DuplicateDevice,
        intent: PlanIntent::DuplicateDevice {
            draft: draft.clone(),
        },
        steps: vec![
            PlanStep {
                id: "copy".into(),
                kind: PlanStepKind::FileRewrite,
                description: format!("copy AVD {} to {}", draft.source_id, draft.target_id),
                compensation: Some(Compensation {
                    description: "remove the duplicated AVD files".into(),
                }),
            },
            PlanStep {
                id: "clean_runtime".into(),
                kind: PlanStepKind::FileRewrite,
                description: "remove runtime locks and stale snapshots from the clone".into(),
                compensation: None,
            },
            PlanStep {
                id: "metadata".into(),
                kind: PlanStepKind::FileRewrite,
                description: format!("set cloned AVD identifier and display name to {display}"),
                compensation: None,
            },
        ],
    })
}

/// Validates that a plan's step structure matches a fresh compilation of its intent,
/// allowing trailing `PlanStepKind::CallerCustom` steps with unique non-empty identifiers.
///
/// Only the structure that determines execution is compared with a fresh
/// compilation, so plans saved before a wording change remain executable.
pub fn validate_plan(plan: &Plan) -> Result<(PlanIntent, Vec<PlanStep>), Error> {
    let expected = match &plan.intent {
        PlanIntent::CreateDevice { draft } => compile_create(draft)?,
        PlanIntent::EditDevice { draft } => compile_edit(draft)?,
        PlanIntent::MoveDevice { draft } => compile_move(draft)?,
        PlanIntent::DuplicateDevice { draft } => compile_duplicate(draft)?,
        _ => return Err(Error::not_implemented("this plan intent")),
    };
    if plan.id != expected.id || plan.kind != expected.kind || plan.steps.len() < expected.steps.len() {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "plan structure does not match its compiled intent",
        ));
    }
    let (builtin_slice, custom_slice) = plan.steps.split_at(expected.steps.len());
    let same_builtin = builtin_slice
        .iter()
        .zip(&expected.steps)
        .all(|(step, expected)| {
            step.id == expected.id
                && step.kind == expected.kind
                && step.compensation.is_some() == expected.compensation.is_some()
        });
    if !same_builtin {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "plan structure does not match its compiled intent",
        ));
    }
    let mut seen_ids = expected
        .steps
        .iter()
        .map(|step| step.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    for custom in custom_slice {
        if custom.kind != PlanStepKind::CallerCustom
            || custom.id.trim().is_empty()
            || custom.compensation.is_some()
            || !seen_ids.insert(custom.id.as_str())
        {
            return Err(Error::new(
                ErrorCode::InvalidInput,
                "invalid caller_custom step in plan",
            ));
        }
    }
    Ok((plan.intent.clone(), custom_slice.to_vec()))
}

fn validate_display_name(display_name: &str) -> Result<(), Error> {
    if display_name.trim().is_empty() {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "display_name must not be empty",
        ));
    }
    if display_name.trim() != display_name {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "display_name must not have leading or trailing whitespace",
        ));
    }
    if display_name.chars().any(char::is_control) {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "display_name must not contain control characters",
        ));
    }
    Ok(())
}

fn validate_target_directory(path: &Path) -> Result<(), Error> {
    if !path.is_absolute() {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "target AVD directory must be an absolute path",
        ));
    }
    if path.file_name().is_none() {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "target AVD directory must not be the filesystem root",
        ));
    }
    if path
        .components()
        .any(|component| matches!(component, Component::CurDir | Component::ParentDir))
    {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "target AVD directory must not contain relative path components",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{AvdId, DefaultBootMode, HardwareConfig, PackageId, PackageKind, ProfileId};

    fn draft() -> CreateDeviceDraft {
        CreateDeviceDraft {
            id: AvdId::new("phone").unwrap(),
            profile: ProfileId::new("medium_phone").unwrap(),
            image: PackageId {
                kind: PackageKind::SystemImage,
                api: Some("36".into()),
                tag: Some("google_apis".into()),
                abi: Some("arm64-v8a".into()),
                qualifier: None,
            },
            display_name: None,
            hardware: HardwareConfig::default(),
        }
    }

    #[test]
    fn reworded_descriptions_remain_executable() {
        let mut plan = compile_create(&draft()).unwrap();
        plan.steps[0].description = "wording from another library version".into();
        assert_eq!(
            validate_plan(&plan).unwrap(),
            (PlanIntent::CreateDevice { draft: draft() }, Vec::new())
        );
    }

    #[test]
    fn validates_trailing_caller_custom_steps() {
        let plan = compile_create(&draft())
            .unwrap()
            .with_custom_step("seed_config", "write caller-specific properties");
        let (_, custom) = validate_plan(&plan).unwrap();
        assert_eq!(custom.len(), 1);
        assert_eq!(custom[0].id, "seed_config");
        assert_eq!(custom[0].kind, PlanStepKind::CallerCustom);
    }

    #[test]
    fn structural_changes_are_rejected() {
        let mut plan = compile_create(&draft()).unwrap();
        plan.steps.swap(1, 2);
        assert_eq!(
            validate_plan(&plan).unwrap_err().code,
            ErrorCode::InvalidInput
        );
    }

    #[test]
    fn custom_hardware_adds_hardware_step_to_create_plan() {
        let mut custom = draft();
        custom.hardware.ram_mib = Some(4096);
        let plan = compile_create(&custom).unwrap();
        assert_eq!(plan.steps.len(), 5);
        assert_eq!(plan.steps[4].id, "hardware");
        assert!(validate_plan(&plan).is_ok());
    }

    #[test]
    fn compiles_and_validates_edit_move_and_duplicate_plans() {
        let edit = compile_edit(&EditDeviceDraft {
            id: AvdId::new("phone").unwrap(),
            display_name: Some("Edited".into()),
            hardware: HardwareConfig {
                cpu_count: Some(6),
                ..HardwareConfig::default()
            },
            default_boot: Some(DefaultBootMode::Cold),
        })
        .unwrap();
        assert_eq!(edit.steps.len(), 3);
        assert!(validate_plan(&edit).is_ok());

        let mv = compile_move(&MoveDeviceDraft {
            id: AvdId::new("phone").unwrap(),
            new_id: Some(AvdId::new("phone_two").unwrap()),
            target_directory: None,
        })
        .unwrap();
        assert_eq!(mv.steps.len(), 2);
        assert!(validate_plan(&mv).is_ok());

        let dup = compile_duplicate(&DuplicateDeviceDraft {
            source_id: AvdId::new("phone").unwrap(),
            target_id: AvdId::new("phone_clone").unwrap(),
            display_name: Some("Clone".into()),
        })
        .unwrap();
        assert_eq!(dup.steps.len(), 3);
        assert!(validate_plan(&dup).is_ok());
    }

    #[test]
    fn rejects_invalid_display_names_custom_compensation_and_ambiguous_move_targets() {
        for bad_name in ["", "   ", " leading", "trailing ", "line1\nhw.ramSize=9999"] {
            let mut bad_create = draft();
            bad_create.display_name = Some(bad_name.into());
            assert_eq!(
                compile_create(&bad_create).unwrap_err().code,
                ErrorCode::InvalidInput,
                "expected invalid_input for {bad_name:?}"
            );
        }

        let mut compensated_custom = compile_create(&draft())
            .unwrap()
            .with_custom_step("hook", "run hook");
        compensated_custom.steps.last_mut().unwrap().compensation = Some(Compensation {
            description: "unsupported custom compensation".into(),
        });
        assert_eq!(
            validate_plan(&compensated_custom).unwrap_err().code,
            ErrorCode::InvalidInput
        );

        let same_id_move = MoveDeviceDraft {
            id: AvdId::new("phone").unwrap(),
            new_id: Some(AvdId::new("phone").unwrap()),
            target_directory: Some(std::path::PathBuf::from("/tmp/phone.avd")),
        };
        assert_eq!(
            compile_move(&same_id_move).unwrap_err().code,
            ErrorCode::InvalidInput
        );

        let relative_component_move = MoveDeviceDraft {
            id: AvdId::new("phone").unwrap(),
            new_id: None,
            target_directory: Some(std::path::PathBuf::from("/tmp/../phone.avd")),
        };
        assert_eq!(
            compile_move(&relative_component_move).unwrap_err().code,
            ErrorCode::InvalidInput
        );
    }
}
