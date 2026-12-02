use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::Duration,
};

use model::{
    AvdId, CapabilityId, CompensationResult, CreateDeviceDraft, DuplicateDeviceDraft,
    EditDeviceDraft, EnvironmentSnapshot, Error, ErrorCode, Event, ImplementationId,
    IncompletePlan, MoveDeviceDraft, OperationResult, PackageId, PackageKind, PlanIntent, PlanKind,
    PlanStep, Policy, Reason, ReasonCode, ToolPreference, PRODUCT_NAME,
};
use process::CancellationToken;
use tokio::sync::mpsc;

use crate::{
    backend::{blocking, tool_path, Backend, RealBackend, COMMAND_TIMEOUT, PACKAGE_TIMEOUT},
    operation::{check_cancelled, emit_output, failed_step as failed, finish_step, start_step},
    routing::Router,
    runtime::ADB_QUERY_TIMEOUT,
};

/// Callback invoked for each `PlanStepKind::CallerCustom` step during plan execution.
pub type CustomStepRunner = Arc<dyn Fn(&PlanStep) -> Result<(), Error> + Send + Sync>;

#[derive(Default)]
pub(crate) struct CustomStepContext {
    pub(crate) steps: Vec<PlanStep>,
    pub(crate) runner: Option<CustomStepRunner>,
}

#[derive(Clone)]
pub(crate) struct ExecutionOptions {
    pub(crate) policy: Policy,
    pub(crate) tool_preference: ToolPreference,
    pub(crate) selected_implementation: Option<ImplementationId>,
    pub(crate) command_timeout: Duration,
    pub(crate) adb_query_timeout: Duration,
    pub(crate) package_timeout: Duration,
    pub(crate) backup_dir: Option<PathBuf>,
}

impl Default for ExecutionOptions {
    fn default() -> Self {
        Self {
            policy: Policy::default(),
            tool_preference: ToolPreference::default(),
            selected_implementation: None,
            command_timeout: COMMAND_TIMEOUT,
            adb_query_timeout: ADB_QUERY_TIMEOUT,
            package_timeout: PACKAGE_TIMEOUT,
            backup_dir: None,
        }
    }
}

fn select_avd_tool(
    snapshot: &EnvironmentSnapshot,
    options: &ExecutionOptions,
    capability: CapabilityId,
) -> Result<bool, Error> {
    let implementation = match options.selected_implementation {
        Some(implementation) => implementation,
        None => Router::with_config(&options.policy, &options.tool_preference)
            .select(capability, snapshot)?,
    };
    match implementation {
        ImplementationId::AvdManager => Ok(true),
        ImplementationId::AndroidCli => Ok(false),
        other => Err(Error::not_implemented(other.as_str())),
    }
}

static ACTIVE_WRITES: OnceLock<Mutex<HashSet<(PathBuf, String)>>> = OnceLock::new();
static NEXT_JOURNAL_TEMP: AtomicU64 = AtomicU64::new(1);
const RECOVERY_LOCK_KEY: &str = "__plan_recovery__";

pub(crate) async fn execute_create(
    operation_id: String,
    draft: CreateDeviceDraft,
    custom: CustomStepContext,
    snapshot: EnvironmentSnapshot,
    options: ExecutionOptions,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
) -> Result<OperationResult, Error> {
    execute_create_with_context(
        operation_id,
        draft,
        custom,
        snapshot,
        options,
        events,
        cancellation,
        Arc::new(RealBackend::new()),
    )
    .await
}

pub(crate) async fn execute_delete(
    id: model::AvdId,
    snapshot: EnvironmentSnapshot,
    options: ExecutionOptions,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
) -> Result<OperationResult, Error> {
    execute_delete_with_backend(
        id,
        snapshot,
        options,
        events,
        cancellation,
        Arc::new(RealBackend::new()),
    )
    .await
}

pub(crate) async fn execute_edit(
    operation_id: String,
    draft: EditDeviceDraft,
    custom: CustomStepContext,
    snapshot: EnvironmentSnapshot,
    options: ExecutionOptions,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
) -> Result<OperationResult, Error> {
    execute_edit_with_context(
        operation_id,
        draft,
        custom,
        snapshot,
        options,
        events,
        cancellation,
        Arc::new(RealBackend::new()),
    )
    .await
}

pub(crate) async fn execute_move(
    operation_id: String,
    draft: MoveDeviceDraft,
    custom: CustomStepContext,
    snapshot: EnvironmentSnapshot,
    options: ExecutionOptions,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
) -> Result<OperationResult, Error> {
    execute_move_with_context(
        operation_id,
        draft,
        custom,
        snapshot,
        options,
        events,
        cancellation,
        Arc::new(RealBackend::new()),
    )
    .await
}

pub(crate) async fn execute_duplicate(
    operation_id: String,
    draft: DuplicateDeviceDraft,
    custom: CustomStepContext,
    snapshot: EnvironmentSnapshot,
    options: ExecutionOptions,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
) -> Result<OperationResult, Error> {
    execute_duplicate_with_context(
        operation_id,
        draft,
        custom,
        snapshot,
        options,
        events,
        cancellation,
        Arc::new(RealBackend::new()),
    )
    .await
}

pub(crate) async fn execute_recover_plans(
    snapshot: EnvironmentSnapshot,
    options: ExecutionOptions,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
) -> Result<OperationResult, Error> {
    execute_recover_plans_with_backend(
        snapshot,
        options,
        events,
        cancellation,
        Arc::new(RealBackend::new()),
    )
    .await
}

fn require_file_operations(policy: &Policy, context: &str) -> Result<(), Error> {
    if policy.file_operations {
        Ok(())
    } else {
        Err(Error::new(
            ErrorCode::PreconditionFailed,
            format!("{context} requires policy.file_operations"),
        ))
    }
}

fn backup_root_for(
    snapshot: &EnvironmentSnapshot,
    backup_dir: Option<&Path>,
    operation_id: &str,
) -> PathBuf {
    match backup_dir {
        Some(dir) => dir.join(operation_id),
        None => snapshot.paths.data_root.join("backups").join(operation_id),
    }
}

async fn execute_recover_plans_with_backend(
    snapshot: EnvironmentSnapshot,
    options: ExecutionOptions,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
    backend: Arc<dyn Backend>,
) -> Result<OperationResult, Error> {
    require_file_operations(&options.policy, "incomplete plan recovery")?;
    check_cancelled(&cancellation)?;
    let recovery_keys = vec![RECOVERY_LOCK_KEY.to_owned()];
    let _recovery_process_lock =
        ProcessWriteLock::acquire(&snapshot.paths.avd_root, &recovery_keys)?;
    let recovery_dir_locks = blocking({
        let root = snapshot.paths.avd_root.clone();
        move || DirectoryLocks::acquire(&root, &recovery_keys)
    })
    .await?;

    let (plans, diagnostics) = blocking({
        let data_root = snapshot.paths.data_root.clone();
        move || {
            let mut diagnostics = Vec::new();
            let plans =
                ::environment::discovery::scan_incomplete_plans(&data_root, &mut diagnostics);
            Ok((plans, diagnostics))
        }
    })
    .await?;

    for diagnostic in diagnostics {
        let _ = events.send(Event::Warning {
            message: diagnostic.message,
        });
    }

    let mut recovered_ids = Vec::new();
    for record in plans {
        check_cancelled(&cancellation)?;
        let (keys, running_ids) = recovery_targets(&record);
        let _item_process_lock = ProcessWriteLock::acquire(&snapshot.paths.avd_root, &keys)?;
        start_step(
            &events,
            &record.operation_id,
            format!("recover interrupted plan {}", record.plan_id),
        );

        let recovered_this = async {
            for id in &running_ids {
                ensure_not_running(
                    backend.as_ref(),
                    id,
                    &snapshot,
                    options.adb_query_timeout,
                    &cancellation,
                )
                .await?;
            }
            let item_dir_locks = blocking({
                let root = snapshot.paths.avd_root.clone();
                let keys = keys.clone();
                move || DirectoryLocks::acquire(&root, &keys)
            })
            .await?;

            let snapshot_for_io = snapshot.clone();
            let record_for_io = record.clone();
            let backup_dir_for_io = options.backup_dir.clone();
            let did_recover = blocking(move || {
                let journal_path = snapshot_for_io
                    .paths
                    .data_root
                    .join("plans")
                    .join(format!("{}.json", record_for_io.operation_id));
                if !journal_path.is_file() {
                    return Ok(false);
                }
                let default_backup_root = || {
                    backup_root_for(
                        &snapshot_for_io,
                        backup_dir_for_io.as_deref(),
                        &record_for_io.operation_id,
                    )
                };
                match &record_for_io.intent {
                    PlanIntent::CreateDevice { draft } => {
                        let source_id = if record_for_io.backup_root.is_some() {
                            AvdId::new(draft.profile.as_str()).unwrap_or_else(|_| draft.id.clone())
                        } else {
                            draft.id.clone()
                        };
                        avdfs::recover_interrupted_create(
                            &snapshot_for_io.paths.avd_root,
                            record_for_io.backup_root.as_deref(),
                            &source_id,
                            &draft.id,
                        )?;
                    }
                    PlanIntent::EditDevice { draft } => {
                        let backup_root = record_for_io
                            .backup_root
                            .clone()
                            .unwrap_or_else(default_backup_root);
                        avdfs::recover_interrupted_edit(
                            &snapshot_for_io.paths.avd_root,
                            &snapshot_for_io.paths.user_root,
                            &backup_root,
                            &draft.id,
                        )?;
                    }
                    PlanIntent::MoveDevice { draft } => {
                        let backup_root = record_for_io
                            .backup_root
                            .clone()
                            .unwrap_or_else(default_backup_root);
                        avdfs::recover_interrupted_move(
                            &snapshot_for_io.paths.avd_root,
                            &snapshot_for_io.paths.user_root,
                            &backup_root,
                            &draft.id,
                            draft.new_id.as_ref(),
                            draft.target_directory.as_deref(),
                        )?;
                    }
                    PlanIntent::DuplicateDevice { draft } => {
                        avdfs::remove_created_artifacts(
                            &snapshot_for_io.paths.avd_root,
                            &draft.target_id,
                        )?;
                    }
                    _ => {}
                }
                match fs::remove_file(&journal_path) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => {
                        return Err(io_error(
                            "remove recovered plan journal",
                            &journal_path,
                            error,
                        ))
                    }
                }
                Ok(true)
            })
            .await?;

            drop(item_dir_locks);
            Ok::<bool, Error>(did_recover)
        }
        .await
        .map_err(|error| failed(error, &record.operation_id))?;

        finish_step(
            &events,
            &record.operation_id,
            format!("recovered interrupted plan {}", record.plan_id),
        );
        if recovered_this {
            recovered_ids.push(record.operation_id);
        }
    }

    drop(recovery_dir_locks);
    Ok(OperationResult::PlansRecovered {
        operation_ids: recovered_ids,
    })
}

fn recovery_targets(record: &IncompletePlan) -> (Vec<String>, Vec<AvdId>) {
    match &record.intent {
        PlanIntent::CreateDevice { draft } => {
            let uses_temp_profile = record.backup_root.is_some();
            let keys = lock_keys_for_create(draft, !uses_temp_profile);
            let mut ids = vec![draft.id.clone()];
            if uses_temp_profile {
                if let Ok(source_id) = AvdId::new(draft.profile.as_str()) {
                    if source_id != draft.id {
                        ids.push(source_id);
                    }
                }
            }
            (keys, ids)
        }
        PlanIntent::EditDevice { draft } => (vec![draft.id.to_string()], vec![draft.id.clone()]),
        PlanIntent::MoveDevice { draft } => {
            let mut keys = vec![draft.id.to_string()];
            let mut ids = vec![draft.id.clone()];
            if let Some(new_id) = &draft.new_id {
                if new_id != &draft.id {
                    keys.push(new_id.to_string());
                    ids.push(new_id.clone());
                }
            }
            keys.sort();
            keys.dedup();
            (keys, ids)
        }
        PlanIntent::DuplicateDevice { draft } => {
            let mut keys = vec![draft.source_id.to_string(), draft.target_id.to_string()];
            keys.sort();
            keys.dedup();
            (keys, vec![draft.target_id.clone()])
        }
        _ => (Vec::new(), Vec::new()),
    }
}

async fn execute_delete_with_backend(
    id: model::AvdId,
    snapshot: EnvironmentSnapshot,
    options: ExecutionOptions,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
    backend: Arc<dyn Backend>,
) -> Result<OperationResult, Error> {
    let _process_lock = ProcessWriteLock::acquire(&snapshot.paths.avd_root, &[id.to_string()])?;
    check_cancelled(&cancellation)?;
    let use_avdmanager = select_avd_tool(&snapshot, &options, CapabilityId::DevicesDelete)?;
    let (existing_directory, is_corrupted) = blocking({
        let root = snapshot.paths.avd_root.clone();
        let user_root = snapshot.paths.user_root.clone();
        let id = id.clone();
        let allow_file_cleanup = options.policy.file_operations;
        move || {
            let store = avdfs::AvdStore::new(&root, &user_root);
            match store.inspect(&id, false)? {
                Ok(metadata) => Ok::<_, Error>((Some(metadata.directory), false)),
                Err(corrupted) if allow_file_cleanup => {
                    Ok((corrupted.avd_path.as_value().cloned(), true))
                }
                Err(corrupted) => Err(Error::new(ErrorCode::PreconditionFailed, corrupted.message)),
            }
        }
    })
    .await?;
    ensure_not_running(
        backend.as_ref(),
        &id,
        &snapshot,
        options.adb_query_timeout,
        &cancellation,
    )
    .await?;

    let directory_locks = blocking({
        let root = snapshot.paths.avd_root.clone();
        let keys = vec![id.to_string()];
        move || DirectoryLocks::acquire(&root, &keys)
    })
    .await?;
    check_cancelled(&cancellation)?;

    start_step(&events, "delete", "delete the Android virtual device");
    let environment = drivers::ToolEnvironment::from(&snapshot);
    let invocation = if use_avdmanager {
        let avdmanager = tool_path(&snapshot, model::TOOL_AVDMANAGER)?;
        drivers::Invocation::avdmanager(
            avdmanager,
            [
                "delete".into(),
                "avd".into(),
                "-n".into(),
                id.as_str().into(),
            ],
        )
        .with_environment(&environment)
    } else {
        let android = tool_path(&snapshot, model::TOOL_ANDROID)?;
        drivers::Invocation::android(
            android,
            &snapshot.paths.sdk_root,
            options.policy.android_cli_metrics,
            [
                "emulator".into(),
                "remove".into(),
                "--force".into(),
                id.as_str().into(),
            ],
        )
        .with_environment(&environment)
    };
    let output = backend
        .execute(invocation, &cancellation, options.command_timeout)
        .await
        .map_err(|error| failed(error, "delete"))?;
    emit_output(&events, &output);
    let tool_result = if use_avdmanager {
        drivers::avdmanager::require_success(&output, "avdmanager failed to delete the AVD")
    } else {
        drivers::android::require_success(&output, "Android CLI failed to delete the AVD")
    };
    let cleanup_corrupted_artifacts = match tool_result {
        Ok(()) => is_corrupted && options.policy.file_operations,
        Err(error)
            if is_corrupted
                && options.policy.file_operations
                && error.code != ErrorCode::Cancelled =>
        {
            true
        }
        Err(error) => return Err(failed(error, "delete")),
    };

    let remains = blocking({
        let root = snapshot.paths.avd_root.clone();
        let user_root = snapshot.paths.user_root.clone();
        let data_root = snapshot.paths.data_root.clone();
        let id = id.clone();
        let existing_directory = existing_directory.clone();
        move || {
            if cleanup_corrupted_artifacts {
                avdfs::remove_created_artifacts(&root, &id)?;
            }
            if let Some(existing_directory) = &existing_directory {
                let standard_directory = root.join(format!("{id}.avd"));
                if existing_directory != &standard_directory && existing_directory.exists() {
                    avdfs::remove_path_if_present(existing_directory)?;
                }
            }
            crate::runtime::remove_device_logs(&data_root, &id)?;
            Ok::<bool, Error>(
                avdfs::AvdStore::new(root, user_root).contains_paths(&id)?
                    || existing_directory.is_some_and(|dir| dir.exists()),
            )
        }
    })
    .await
    .map_err(|error| failed(error, "delete"))?;
    if remains {
        return Err(failed(
            Error::new(
                ErrorCode::Internal,
                format!("Android virtual device {id} remained after deletion"),
            ),
            "delete",
        ));
    }
    finish_step(&events, "delete", "Android virtual device deleted");
    drop(directory_locks);
    Ok(OperationResult::DeviceDeleted { id })
}

#[cfg(test)]
async fn execute_create_with_backend(
    operation_id: String,
    draft: CreateDeviceDraft,
    snapshot: EnvironmentSnapshot,
    metrics: model::AndroidCliMetrics,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
    backend: Arc<dyn Backend>,
) -> Result<OperationResult, Error> {
    let mut options = ExecutionOptions::default();
    options.policy.android_cli_metrics = metrics;
    execute_create_with_context(
        operation_id,
        draft,
        CustomStepContext::default(),
        snapshot,
        options,
        events,
        cancellation,
        backend,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn execute_create_with_context(
    operation_id: String,
    draft: CreateDeviceDraft,
    custom: CustomStepContext,
    snapshot: EnvironmentSnapshot,
    options: ExecutionOptions,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
    backend: Arc<dyn Backend>,
) -> Result<OperationResult, Error> {
    require_file_operations(&options.policy, "plan execution")?;
    validate_image(&draft.image)?;
    draft.hardware.validate()?;
    let capability = if draft.hardware.is_default() {
        CapabilityId::DevicesPlanCreate
    } else {
        CapabilityId::DevicesPlanCreateCustomHardware
    };
    let use_avdmanager = select_avd_tool(&snapshot, &options, capability)?;
    let keys = lock_keys_for_create(&draft, use_avdmanager);
    let _process_lock = ProcessWriteLock::acquire(&snapshot.paths.avd_root, &keys)?;
    let missing_packages = preflight(
        backend.as_ref(),
        &draft,
        &snapshot,
        &options.policy,
        &options.tool_preference,
        use_avdmanager,
        options.adb_query_timeout,
        &cancellation,
    )
    .await?;

    check_cancelled(&cancellation)?;
    let directory_locks = blocking({
        let root = snapshot.paths.avd_root.clone();
        move || DirectoryLocks::acquire(&root, &keys)
    })
    .await?;
    blocking({
        let root = snapshot.paths.avd_root.clone();
        let user_root = snapshot.paths.user_root.clone();
        let source = (!use_avdmanager).then(|| draft.profile.clone());
        let target = draft.id.clone();
        move || check_name_conflicts(&root, &user_root, source.as_ref(), &target)
    })
    .await?;

    let plan_id = format!("create:{}", draft.id);
    let backup_root = (!use_avdmanager)
        .then(|| backup_root_for(&snapshot, options.backup_dir.as_deref(), &operation_id));
    let journal = PlanJournal::begin(
        &snapshot.paths.data_root,
        &operation_id,
        &plan_id,
        PlanKind::CreateDevice,
        PlanIntent::CreateDevice {
            draft: draft.clone(),
        },
        backup_root.clone(),
    )
    .await?;

    let environment = drivers::ToolEnvironment::from(&snapshot);
    let invocation = if use_avdmanager {
        let avdmanager = tool_path(&snapshot, model::TOOL_AVDMANAGER)?;
        let target_dir = snapshot.paths.avd_root.join(format!("{}.avd", draft.id));
        drivers::Invocation::avdmanager(
            avdmanager,
            [
                "create".into(),
                "avd".into(),
                "-n".into(),
                draft.id.as_str().into(),
                "-k".into(),
                draft.image.render_semicolon(),
                "-d".into(),
                draft.profile.as_str().into(),
                "-p".into(),
                target_dir.to_string_lossy().into_owned(),
            ],
        )
        .with_environment(&environment)
        .with_stdin("no\n")
    } else {
        let android = tool_path(&snapshot, model::TOOL_ANDROID)?;
        drivers::Invocation::android(
            android,
            &snapshot.paths.sdk_root,
            options.policy.android_cli_metrics,
            [
                "emulator".into(),
                "create".into(),
                draft.profile.as_str().into(),
            ],
        )
        .with_environment(&environment)
    };

    let mut created = false;
    let mut implicitly_installed = Vec::new();
    let transaction = Arc::new(Mutex::new(None::<avdfs::CreateTransaction>));
    let result = async {
        start_step(&events, "create", "create an AVD from the selected profile");
        for missing_package in &missing_packages {
            crate::packages::install_missing_package(
                missing_package,
                &snapshot,
                &options.policy,
                &options.tool_preference,
                options.package_timeout,
                &events,
                &cancellation,
                backend.as_ref(),
            )
            .await
            .map_err(|error| failed(error, "create"))?;
            implicitly_installed.push(missing_package.render_semicolon());
        }
        let output = match backend
            .execute(invocation, &cancellation, options.command_timeout)
            .await
        {
            Ok(output) => output,
            Err(error) => {
                created = matches!(error.code, ErrorCode::Cancelled | ErrorCode::Timeout);
                return Err(failed(error, "create"));
            }
        };
        emit_output(&events, &output);
        if use_avdmanager {
            drivers::avdmanager::require_success(&output, "avdmanager failed to create an AVD")
                .map_err(|error| failed(error, "create"))?;
        } else {
            drivers::android::require_success(&output, "Android CLI failed to create an AVD")
                .map_err(|error| failed(error, "create"))?;
        }
        created = true;
        journal.record_step("create").await?;
        finish_step(
            &events,
            "create",
            if use_avdmanager {
                "AVD created"
            } else {
                "temporary profile created"
            },
        );

        check_cancelled(&cancellation).map_err(|error| failed(error, "rename"))?;
        start_step(
            &events,
            "rename",
            if use_avdmanager {
                "verify AVD identifier and index paths"
            } else {
                "move the AVD to its target identifier"
            },
        );
        let created_transaction = blocking({
            let root = snapshot.paths.avd_root.clone();
            let user_root = snapshot.paths.user_root.clone();
            let source = if use_avdmanager {
                draft.id.clone()
            } else {
                model::AvdId::new(draft.profile.as_str()).map_err(Error::from)?
            };
            let target = draft.id.clone();
            move || avdfs::CreateTransaction::begin(root, user_root, backup_root, source, target)
        })
        .await
        .map_err(|error| failed(error, "rename"))?;
        *transaction
            .lock()
            .map_err(|_| Error::new(ErrorCode::Internal, "transaction lock is poisoned"))? =
            Some(created_transaction);
        transaction_action(&transaction, |transaction| transaction.rename())
            .await
            .map_err(|error| failed(error, "rename"))?;
        journal.record_step("rename").await?;
        finish_step(&events, "rename", "AVD identifier and paths rewritten");

        check_cancelled(&cancellation).map_err(|error| failed(error, "image"))?;
        start_step(&events, "image", "configure the selected system image");
        let image = draft.image.clone();
        transaction_action(&transaction, move |transaction| {
            transaction.set_image(&image)
        })
        .await
        .map_err(|error| failed(error, "image"))?;
        journal.record_step("image").await?;
        finish_step(&events, "image", "system image and target rewritten");

        check_cancelled(&cancellation).map_err(|error| failed(error, "display_name"))?;
        start_step(&events, "display_name", "set the AVD display name");
        let display_name = draft
            .display_name
            .clone()
            .unwrap_or_else(|| draft.id.as_str().to_owned());
        transaction_action(&transaction, move |transaction| {
            transaction.set_display_name(&display_name)
        })
        .await
        .map_err(|error| failed(error, "display_name"))?;
        journal
            .record_step("display_name")
            .await
            .map_err(|error| failed(error, "display_name"))?;

        let last_builtin_step = if draft.hardware.is_default() {
            ("display_name", "display name rewritten and AVD verified")
        } else {
            finish_step(&events, "display_name", "display name rewritten");
            check_cancelled(&cancellation).map_err(|error| failed(error, "hardware"))?;
            start_step(&events, "hardware", "apply custom hardware configuration");
            let hardware = draft.hardware.clone();
            transaction_action(&transaction, move |transaction| {
                transaction.set_hardware(&hardware)
            })
            .await
            .map_err(|error| failed(error, "hardware"))?;
            journal
                .record_step("hardware")
                .await
                .map_err(|error| failed(error, "hardware"))?;
            (
                "hardware",
                "custom hardware configuration applied and AVD verified",
            )
        };

        run_custom_steps_and_finalize(
            &custom,
            last_builtin_step,
            &journal,
            &events,
            &cancellation,
            || async {
                verify_created_device(&snapshot, &draft).await?;
                transaction_action(&transaction, avdfs::CreateTransaction::commit).await
            },
        )
        .await?;
        Ok(OperationResult::PlanCompleted { plan_id })
    }
    .await;

    let final_result = match result {
        Ok(value) => Ok(value),
        Err(mut error) => {
            if !implicitly_installed.is_empty() {
                let _ = events.send(Event::Warning {
                    message: format!(
                        "implicitly installed SDK package(s) remain cached in SDK: {}",
                        implicitly_installed.join(", ")
                    ),
                });
            }
            if created || transaction_has_value(&transaction) {
                compensate(
                    &events,
                    &transaction,
                    &snapshot.paths.avd_root,
                    &draft,
                    use_avdmanager,
                    &mut error,
                )
                .await;
            }
            Err(error)
        }
    };
    journal.finish().await;
    drop(directory_locks);
    final_result
}

#[cfg(test)]
async fn execute_edit_with_backend(
    operation_id: String,
    draft: EditDeviceDraft,
    snapshot: EnvironmentSnapshot,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
    backend: Arc<dyn Backend>,
) -> Result<OperationResult, Error> {
    execute_edit_with_context(
        operation_id,
        draft,
        CustomStepContext::default(),
        snapshot,
        ExecutionOptions::default(),
        events,
        cancellation,
        backend,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn execute_edit_with_context(
    operation_id: String,
    draft: EditDeviceDraft,
    custom: CustomStepContext,
    snapshot: EnvironmentSnapshot,
    options: ExecutionOptions,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
    backend: Arc<dyn Backend>,
) -> Result<OperationResult, Error> {
    require_file_operations(&options.policy, "plan execution")?;
    draft.hardware.validate()?;
    let keys = vec![draft.id.to_string()];
    let _process_lock = ProcessWriteLock::acquire(&snapshot.paths.avd_root, &keys)?;
    check_cancelled(&cancellation)?;
    ensure_not_running(
        backend.as_ref(),
        &draft.id,
        &snapshot,
        options.adb_query_timeout,
        &cancellation,
    )
    .await?;

    let directory_locks = blocking({
        let root = snapshot.paths.avd_root.clone();
        move || DirectoryLocks::acquire(&root, &keys)
    })
    .await?;

    let plan_id = format!("edit:{}", draft.id);
    let backup_root = backup_root_for(&snapshot, options.backup_dir.as_deref(), &operation_id);
    let journal = PlanJournal::begin(
        &snapshot.paths.data_root,
        &operation_id,
        &plan_id,
        PlanKind::EditDevice,
        PlanIntent::EditDevice {
            draft: draft.clone(),
        },
        Some(backup_root.clone()),
    )
    .await?;

    let first_step = if draft.display_name.is_some() {
        "display_name"
    } else if !draft.hardware.is_default() {
        "hardware"
    } else {
        "default_boot"
    };
    let tx = match blocking({
        let root = snapshot.paths.avd_root.clone();
        let user_root = snapshot.paths.user_root.clone();
        let id = draft.id.clone();
        move || avdfs::EditTransaction::begin(root, user_root, backup_root, id)
    })
    .await
    {
        Ok(tx) => tx,
        Err(error) => {
            journal.finish().await;
            return Err(failed(error, first_step));
        }
    };
    let transaction = Arc::new(Mutex::new(Some(tx)));

    let result: Result<OperationResult, Error> = async {
        let mut pending_finish: Option<(&'static str, &'static str)> = None;
        if let Some(display_name) = draft.display_name.clone() {
            check_cancelled(&cancellation).map_err(|error| failed(error, "display_name"))?;
            start_step(&events, "display_name", "set the AVD display name");
            edit_transaction_action(&transaction, move |tx| tx.set_display_name(&display_name))
                .await
                .map_err(|error| failed(error, "display_name"))?;
            journal
                .record_step("display_name")
                .await
                .map_err(|error| failed(error, "display_name"))?;
            pending_finish = Some(("display_name", "display name updated"));
        }
        if !draft.hardware.is_default() {
            if let Some((step_id, msg)) = pending_finish.take() {
                finish_step(&events, step_id, msg);
            }
            check_cancelled(&cancellation).map_err(|error| failed(error, "hardware"))?;
            start_step(
                &events,
                "hardware",
                "apply hardware configuration overrides",
            );
            let hardware = draft.hardware.clone();
            edit_transaction_action(&transaction, move |tx| tx.set_hardware(&hardware))
                .await
                .map_err(|error| failed(error, "hardware"))?;
            journal
                .record_step("hardware")
                .await
                .map_err(|error| failed(error, "hardware"))?;
            pending_finish = Some(("hardware", "hardware configuration updated"));
        }
        if let Some(boot) = draft.default_boot {
            if let Some((step_id, msg)) = pending_finish.take() {
                finish_step(&events, step_id, msg);
            }
            check_cancelled(&cancellation).map_err(|error| failed(error, "default_boot"))?;
            start_step(&events, "default_boot", "update default boot mode");
            edit_transaction_action(&transaction, move |tx| tx.set_default_boot(boot))
                .await
                .map_err(|error| failed(error, "default_boot"))?;
            journal
                .record_step("default_boot")
                .await
                .map_err(|error| failed(error, "default_boot"))?;
            pending_finish = Some(("default_boot", "default boot mode updated"));
        }
        let last_builtin_step = pending_finish.ok_or_else(|| {
            Error::new(
                ErrorCode::InvalidInput,
                "edit plan requires at least one configuration change",
            )
        })?;
        run_custom_steps_and_finalize(
            &custom,
            last_builtin_step,
            &journal,
            &events,
            &cancellation,
            || async {
                let root = snapshot.paths.avd_root.clone();
                let user_root = snapshot.paths.user_root.clone();
                let id = draft.id.clone();
                let expected_display = draft.display_name.clone();
                blocking(move || {
                    let metadata = avdfs::AvdStore::new(root, user_root).get(&id)?;
                    if let Some(expected) = expected_display {
                        if metadata.display_name.as_deref() != Some(expected.as_str()) {
                            return Err(Error::new(
                                ErrorCode::Internal,
                                "edited AVD failed post-execution display name verification",
                            ));
                        }
                    }
                    Ok(())
                })
                .await?;
                edit_transaction_action(&transaction, avdfs::EditTransaction::commit).await
            },
        )
        .await?;
        Ok(OperationResult::PlanCompleted { plan_id })
    }
    .await;

    let final_result = match result {
        Ok(value) => Ok(value),
        Err(mut error) => {
            let description = "restore the original AVD configuration";
            let _ = events.send(Event::CompensationStarted {
                step: first_step.into(),
                message: description.into(),
            });
            let outcome =
                edit_transaction_action(&transaction, avdfs::EditTransaction::compensate).await;
            let (succeeded, message) = match outcome {
                Ok(()) => (true, "original AVD configuration restored".into()),
                Err(comp_error) => (false, comp_error.message),
            };
            let _ = events.send(Event::CompensationFinished {
                step: first_step.into(),
                succeeded,
                message: message.clone(),
            });
            error.compensations.push(CompensationResult {
                step: first_step.into(),
                succeeded,
                message,
            });
            Err(error)
        }
    };
    journal.finish().await;
    drop(directory_locks);
    final_result
}

#[cfg(test)]
async fn execute_move_with_backend(
    operation_id: String,
    draft: MoveDeviceDraft,
    snapshot: EnvironmentSnapshot,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
    backend: Arc<dyn Backend>,
) -> Result<OperationResult, Error> {
    execute_move_with_context(
        operation_id,
        draft,
        CustomStepContext::default(),
        snapshot,
        ExecutionOptions::default(),
        events,
        cancellation,
        backend,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn execute_move_with_context(
    operation_id: String,
    draft: MoveDeviceDraft,
    custom: CustomStepContext,
    snapshot: EnvironmentSnapshot,
    options: ExecutionOptions,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
    backend: Arc<dyn Backend>,
) -> Result<OperationResult, Error> {
    require_file_operations(&options.policy, "plan execution")?;
    let mut keys = vec![draft.id.to_string()];
    if let Some(new_id) = &draft.new_id {
        keys.push(new_id.to_string());
        keys.sort();
        keys.dedup();
    }
    let _process_lock = ProcessWriteLock::acquire(&snapshot.paths.avd_root, &keys)?;
    check_cancelled(&cancellation)?;
    ensure_not_running(
        backend.as_ref(),
        &draft.id,
        &snapshot,
        options.adb_query_timeout,
        &cancellation,
    )
    .await?;
    if let Some(new_id) = &draft.new_id {
        if new_id != &draft.id {
            ensure_not_running(
                backend.as_ref(),
                new_id,
                &snapshot,
                options.adb_query_timeout,
                &cancellation,
            )
            .await?;
        }
    }

    let directory_locks = blocking({
        let root = snapshot.paths.avd_root.clone();
        move || DirectoryLocks::acquire(&root, &keys)
    })
    .await?;

    blocking({
        let root = snapshot.paths.avd_root.clone();
        let user_root = snapshot.paths.user_root.clone();
        let draft = draft.clone();
        move || {
            let store = avdfs::AvdStore::new(&root, &user_root);
            let source = store.get(&draft.id)?;
            if let Some(new_id) = &draft.new_id {
                if new_id != &draft.id && store.contains_paths(new_id)? {
                    return Err(Error::new(
                        ErrorCode::NameConflict,
                        format!("Android virtual device {new_id} already exists"),
                    ));
                }
            }
            if let Some(target_dir) = &draft.target_directory {
                if target_dir != &source.directory
                    && (target_dir.starts_with(&source.directory)
                        || source.directory.starts_with(target_dir))
                {
                    return Err(Error::new(
                        ErrorCode::InvalidInput,
                        format!(
                            "target AVD directory {} must not overlap source directory {}",
                            target_dir.display(),
                            source.directory.display()
                        ),
                    ));
                }
                if target_dir != &source.directory && target_dir.exists() {
                    return Err(Error::new(
                        ErrorCode::NameConflict,
                        format!(
                            "target AVD directory {} already exists",
                            target_dir.display()
                        ),
                    ));
                }
            }
            Ok(())
        }
    })
    .await?;

    let plan_id = format!("move:{}", draft.id);
    let backup_root = backup_root_for(&snapshot, options.backup_dir.as_deref(), &operation_id);
    let journal = PlanJournal::begin(
        &snapshot.paths.data_root,
        &operation_id,
        &plan_id,
        PlanKind::MoveDevice,
        PlanIntent::MoveDevice {
            draft: draft.clone(),
        },
        Some(backup_root.clone()),
    )
    .await?;

    let tx = match blocking({
        let root = snapshot.paths.avd_root.clone();
        let user_root = snapshot.paths.user_root.clone();
        let draft = draft.clone();
        move || {
            avdfs::MoveTransaction::begin(
                root,
                user_root,
                backup_root,
                draft.id,
                draft.new_id,
                draft.target_directory,
            )
        }
    })
    .await
    {
        Ok(tx) => tx,
        Err(error) => {
            journal.finish().await;
            return Err(failed(error, "relocate"));
        }
    };
    let transaction = Arc::new(Mutex::new(Some(tx)));

    let result: Result<OperationResult, Error> = async {
        check_cancelled(&cancellation).map_err(|error| failed(error, "relocate"))?;
        start_step(&events, "relocate", "relocate the AVD files");
        move_transaction_action(&transaction, avdfs::MoveTransaction::relocate)
            .await
            .map_err(|error| failed(error, "relocate"))?;
        journal
            .record_step("relocate")
            .await
            .map_err(|error| failed(error, "relocate"))?;
        finish_step(&events, "relocate", "AVD files relocated");

        check_cancelled(&cancellation).map_err(|error| failed(error, "metadata"))?;
        start_step(
            &events,
            "metadata",
            "rewrite AVD index and configuration paths",
        );
        move_transaction_action(&transaction, avdfs::MoveTransaction::rewrite_metadata)
            .await
            .map_err(|error| failed(error, "metadata"))?;
        journal
            .record_step("metadata")
            .await
            .map_err(|error| failed(error, "metadata"))?;

        run_custom_steps_and_finalize(
            &custom,
            ("metadata", "AVD metadata rewritten"),
            &journal,
            &events,
            &cancellation,
            || async {
                blocking({
                    let root = snapshot.paths.avd_root.clone();
                    let user_root = snapshot.paths.user_root.clone();
                    let transaction = Arc::clone(&transaction);
                    move || {
                        let guard = transaction.lock().map_err(|_| {
                            Error::new(ErrorCode::Internal, "transaction lock poisoned")
                        })?;
                        let tx = guard.as_ref().ok_or_else(|| {
                            Error::new(ErrorCode::Internal, "missing move transaction")
                        })?;
                        let metadata = avdfs::AvdStore::new(root, user_root).get(tx.target_id())?;
                        if metadata.directory != tx.target_directory() {
                            return Err(Error::new(
                                ErrorCode::Internal,
                                "moved AVD failed post-execution directory verification",
                            ));
                        }
                        Ok(())
                    }
                })
                .await?;
                move_transaction_action(&transaction, avdfs::MoveTransaction::commit).await
            },
        )
        .await?;
        Ok(OperationResult::PlanCompleted { plan_id })
    }
    .await;

    let final_result = match result {
        Ok(value) => Ok(value),
        Err(mut error) => {
            let description = "restore the original AVD directory and index";
            let _ = events.send(Event::CompensationStarted {
                step: "relocate".into(),
                message: description.into(),
            });
            let outcome =
                move_transaction_action(&transaction, avdfs::MoveTransaction::compensate).await;
            let (succeeded, message) = match outcome {
                Ok(()) => (true, "original AVD directory and index restored".into()),
                Err(comp_error) => (false, comp_error.message),
            };
            let _ = events.send(Event::CompensationFinished {
                step: "relocate".into(),
                succeeded,
                message: message.clone(),
            });
            error.compensations.push(CompensationResult {
                step: "relocate".into(),
                succeeded,
                message,
            });
            Err(error)
        }
    };
    journal.finish().await;
    drop(directory_locks);
    final_result
}

#[cfg(test)]
async fn execute_duplicate_with_backend(
    draft: DuplicateDeviceDraft,
    snapshot: EnvironmentSnapshot,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
    backend: Arc<dyn Backend>,
) -> Result<OperationResult, Error> {
    execute_duplicate_with_context(
        "op-duplicate-test".into(),
        draft,
        CustomStepContext::default(),
        snapshot,
        ExecutionOptions::default(),
        events,
        cancellation,
        backend,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn execute_duplicate_with_context(
    operation_id: String,
    draft: DuplicateDeviceDraft,
    custom: CustomStepContext,
    snapshot: EnvironmentSnapshot,
    options: ExecutionOptions,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
    backend: Arc<dyn Backend>,
) -> Result<OperationResult, Error> {
    require_file_operations(&options.policy, "plan execution")?;
    let mut keys = vec![draft.source_id.to_string(), draft.target_id.to_string()];
    keys.sort();
    keys.dedup();
    let _process_lock = ProcessWriteLock::acquire(&snapshot.paths.avd_root, &keys)?;
    check_cancelled(&cancellation)?;
    ensure_not_running(
        backend.as_ref(),
        &draft.source_id,
        &snapshot,
        options.adb_query_timeout,
        &cancellation,
    )
    .await?;
    ensure_not_running(
        backend.as_ref(),
        &draft.target_id,
        &snapshot,
        options.adb_query_timeout,
        &cancellation,
    )
    .await?;

    let directory_locks = blocking({
        let root = snapshot.paths.avd_root.clone();
        move || DirectoryLocks::acquire(&root, &keys)
    })
    .await?;

    blocking({
        let root = snapshot.paths.avd_root.clone();
        let user_root = snapshot.paths.user_root.clone();
        let draft = draft.clone();
        move || {
            let store = avdfs::AvdStore::new(&root, &user_root);
            store.get(&draft.source_id)?;
            if store.contains_paths(&draft.target_id)? {
                return Err(Error::new(
                    ErrorCode::NameConflict,
                    format!("Android virtual device {} already exists", draft.target_id),
                ));
            }
            Ok(())
        }
    })
    .await?;

    let plan_id = format!("duplicate:{}->{}", draft.source_id, draft.target_id);
    let journal = PlanJournal::begin(
        &snapshot.paths.data_root,
        &operation_id,
        &plan_id,
        PlanKind::DuplicateDevice,
        PlanIntent::DuplicateDevice {
            draft: draft.clone(),
        },
        None,
    )
    .await?;

    let tx = match blocking({
        let root = snapshot.paths.avd_root.clone();
        let user_root = snapshot.paths.user_root.clone();
        let source_id = draft.source_id.clone();
        let target_id = draft.target_id.clone();
        move || avdfs::DuplicateTransaction::begin(root, user_root, source_id, target_id)
    })
    .await
    {
        Ok(tx) => tx,
        Err(error) => {
            journal.finish().await;
            return Err(failed(error, "copy"));
        }
    };
    let transaction = Arc::new(Mutex::new(Some(tx)));

    let result: Result<OperationResult, Error> = async {
        check_cancelled(&cancellation).map_err(|error| failed(error, "copy"))?;
        start_step(&events, "copy", "copy source AVD files to target");
        let cancel_for_copy = cancellation.clone();
        duplicate_transaction_action(&transaction, move |tx| {
            tx.copy_files_with_cancel(|| cancel_for_copy.is_cancelled())
        })
        .await
        .map_err(|error| failed(error, "copy"))?;
        journal
            .record_step("copy")
            .await
            .map_err(|error| failed(error, "copy"))?;
        finish_step(&events, "copy", "AVD files copied");

        check_cancelled(&cancellation).map_err(|error| failed(error, "clean_runtime"))?;
        start_step(
            &events,
            "clean_runtime",
            "remove runtime locks and stale snapshots from clone",
        );
        duplicate_transaction_action(
            &transaction,
            avdfs::DuplicateTransaction::clean_runtime_state,
        )
        .await
        .map_err(|error| failed(error, "clean_runtime"))?;
        journal
            .record_step("clean_runtime")
            .await
            .map_err(|error| failed(error, "clean_runtime"))?;
        finish_step(
            &events,
            "clean_runtime",
            "runtime locks and snapshots cleaned",
        );

        check_cancelled(&cancellation).map_err(|error| failed(error, "metadata"))?;
        start_step(
            &events,
            "metadata",
            "rewrite cloned AVD identifier and display name",
        );
        let display_name = draft
            .display_name
            .clone()
            .unwrap_or_else(|| draft.target_id.as_str().to_owned());
        let expected_display = display_name.clone();
        duplicate_transaction_action(&transaction, move |tx| tx.rewrite_metadata(&display_name))
            .await
            .map_err(|error| failed(error, "metadata"))?;
        journal
            .record_step("metadata")
            .await
            .map_err(|error| failed(error, "metadata"))?;

        run_custom_steps_and_finalize(
            &custom,
            ("metadata", "cloned AVD metadata rewritten"),
            &journal,
            &events,
            &cancellation,
            || async {
                blocking({
                    let root = snapshot.paths.avd_root.clone();
                    let user_root = snapshot.paths.user_root.clone();
                    let target_id = draft.target_id.clone();
                    move || {
                        let metadata = avdfs::AvdStore::new(root, user_root).get(&target_id)?;
                        if metadata.display_name.as_deref() != Some(expected_display.as_str()) {
                            return Err(Error::new(
                                ErrorCode::Internal,
                                "duplicated AVD failed post-execution metadata verification",
                            ));
                        }
                        Ok(())
                    }
                })
                .await
            },
        )
        .await?;

        Ok(OperationResult::PlanCompleted { plan_id })
    }
    .await;

    let final_result = match result {
        Ok(value) => Ok(value),
        Err(mut error) => {
            let description = "remove the duplicated AVD files";
            let _ = events.send(Event::CompensationStarted {
                step: "copy".into(),
                message: description.into(),
            });
            let outcome =
                duplicate_transaction_action(&transaction, avdfs::DuplicateTransaction::compensate)
                    .await;
            let (succeeded, message) = match outcome {
                Ok(()) => (true, "duplicated AVD files removed".into()),
                Err(comp_error) => (false, comp_error.message),
            };
            let _ = events.send(Event::CompensationFinished {
                step: "copy".into(),
                succeeded,
                message: message.clone(),
            });
            error.compensations.push(CompensationResult {
                step: "copy".into(),
                succeeded,
                message,
            });
            Err(error)
        }
    };
    journal.finish().await;
    drop(directory_locks);
    final_result
}

async fn run_custom_steps_and_finalize<F, Fut>(
    custom: &CustomStepContext,
    last_builtin_step: (&str, &str),
    journal: &PlanJournal,
    events: &mpsc::UnboundedSender<Event>,
    cancellation: &CancellationToken,
    finalize: F,
) -> Result<(), Error>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<(), Error>>,
{
    if custom.steps.is_empty() {
        finalize()
            .await
            .map_err(|error| failed(error, last_builtin_step.0))?;
        finish_step(events, last_builtin_step.0, last_builtin_step.1);
        return Ok(());
    }

    finish_step(events, last_builtin_step.0, last_builtin_step.1);
    let Some(runner) = custom.runner.as_ref() else {
        let first = &custom.steps[0].id;
        return Err(failed(
            Error::new(
                ErrorCode::PreconditionFailed,
                "plan contains caller_custom steps; provide a custom step runner",
            ),
            first,
        ));
    };
    for (index, step) in custom.steps.iter().enumerate() {
        check_cancelled(cancellation).map_err(|error| failed(error, &step.id))?;
        start_step(events, &step.id, &step.description);
        let runner = Arc::clone(runner);
        let step_clone = step.clone();
        blocking(move || runner(&step_clone))
            .await
            .map_err(|error| failed(error, &step.id))?;
        journal
            .record_step(&step.id)
            .await
            .map_err(|error| failed(error, &step.id))?;
        if index + 1 < custom.steps.len() {
            finish_step(events, &step.id, "caller custom step completed");
        }
    }
    let last_custom = custom
        .steps
        .last()
        .expect("custom.steps was checked non-empty");
    finalize()
        .await
        .map_err(|error| failed(error, &last_custom.id))?;
    finish_step(events, &last_custom.id, "caller custom step completed");
    Ok(())
}

#[derive(Clone)]
struct PlanJournal {
    path: PathBuf,
    record: Arc<Mutex<IncompletePlan>>,
}

impl PlanJournal {
    async fn begin(
        data_root: &Path,
        operation_id: &str,
        plan_id: &str,
        kind: PlanKind,
        intent: PlanIntent,
        backup_root: Option<PathBuf>,
    ) -> Result<Self, Error> {
        let plans_dir = data_root.join("plans");
        let path = plans_dir.join(format!("{operation_id}.json"));
        let record = IncompletePlan {
            operation_id: operation_id.into(),
            owner_pid: std::process::id(),
            plan_id: plan_id.into(),
            kind,
            intent,
            completed_steps: Vec::new(),
            backup_root,
        };
        let encoded = serde_json::to_string_pretty(&record)
            .map_err(|error| Error::new(ErrorCode::Internal, error.to_string()))?;
        let path_for_write = path.clone();
        blocking(move || write_journal_atomic(&path_for_write, &encoded, true)).await?;
        Ok(Self {
            path,
            record: Arc::new(Mutex::new(record)),
        })
    }

    async fn record_step(&self, step_id: &str) -> Result<(), Error> {
        let encoded = {
            let mut guard = self
                .record
                .lock()
                .map_err(|_| Error::new(ErrorCode::Internal, "plan journal lock poisoned"))?;
            guard.completed_steps.push(step_id.into());
            serde_json::to_string_pretty(&*guard)
                .map_err(|error| Error::new(ErrorCode::Internal, error.to_string()))?
        };
        let path = self.path.clone();
        blocking(move || write_journal_atomic(&path, &encoded, false)).await
    }

    async fn finish(&self) {
        let path = self.path.clone();
        let _ = blocking(move || match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(io_error("remove plan journal", &path, error)),
        })
        .await;
    }
}

fn write_journal_atomic(path: &Path, contents: &str, create_only: bool) -> Result<(), Error> {
    let parent = path.parent().ok_or_else(|| {
        Error::new(
            ErrorCode::Internal,
            format!("plan journal {} has no parent directory", path.display()),
        )
    })?;
    fs::create_dir_all(parent)
        .map_err(|error| io_error("create plan journal directory", parent, error))?;
    if create_only && path.exists() {
        return Err(Error::new(
            ErrorCode::PreconditionFailed,
            format!("plan journal {} already exists", path.display()),
        ));
    }
    let temporary = parent.join(format!(
        ".{PRODUCT_NAME}-journal-{}-{}.tmp",
        std::process::id(),
        NEXT_JOURNAL_TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|error| io_error("create temporary plan journal", &temporary, error))?;
        file.write_all(contents.as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|error| io_error("write temporary plan journal", &temporary, error))?;
        fs::rename(&temporary, path).map_err(|error| io_error("replace plan journal", path, error))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[allow(clippy::too_many_arguments)]
async fn preflight(
    backend: &dyn Backend,
    draft: &CreateDeviceDraft,
    snapshot: &EnvironmentSnapshot,
    policy: &Policy,
    tool_preference: &ToolPreference,
    use_avdmanager: bool,
    adb_query_timeout: Duration,
    cancellation: &CancellationToken,
) -> Result<Vec<PackageId>, Error> {
    if use_avdmanager {
        tool_path(snapshot, model::TOOL_AVDMANAGER)?;
    } else {
        tool_path(snapshot, model::TOOL_ANDROID)?;
    }
    tool_path(snapshot, model::TOOL_EMULATOR)?;
    tool_path(snapshot, model::TOOL_ADB)?;

    for (kind, name) in [
        (PackageKind::Emulator, "emulator"),
        (PackageKind::PlatformTools, "platform-tools"),
    ] {
        if !has_installed_package(snapshot, kind) {
            let message = format!("required SDK package {name} is not installed");
            let reason = Reason::with_remedies(
                ReasonCode::CapabilityUnavailable,
                message.clone(),
                vec![::environment::sdk_package_remedy(
                    &snapshot.paths.sdk_root,
                    name,
                    &format!("the Android SDK `{name}` package"),
                )],
            );
            return Err(
                Error::new(ErrorCode::PreconditionFailed, message).with_reasons(vec![reason])
            );
        }
    }

    let mut missing_packages = Vec::new();
    let image_in_snapshot = snapshot
        .installed_packages
        .iter()
        .any(|package| package.installed && package.id == draft.image)
        && snapshot
            .paths
            .sdk_root
            .join(draft.image.render_slash())
            .is_dir();
    let image_installed = image_in_snapshot
        || ::environment::discovery::has_installed_package_on_disk(
            &snapshot.paths.sdk_root,
            &draft.image,
        );
    if !image_installed {
        if policy.implicit_install {
            missing_packages.push(draft.image.clone());
        } else {
            let semicolon = draft.image.render_semicolon();
            let slash = draft.image.render_slash();
            let message = format!("system image {semicolon} is not installed");
            let reason = Reason::with_remedies(
                ReasonCode::CapabilityUnavailable,
                message.clone(),
                vec![::environment::sdk_package_remedy(
                    &snapshot.paths.sdk_root,
                    &slash,
                    &format!("system image {semicolon}"),
                )],
            );
            return Err(Error::new(ErrorCode::PackageNotFound, message).with_reasons(vec![reason]));
        }
    }

    if !missing_packages.is_empty() {
        crate::packages::select_package_tool(
            snapshot,
            policy,
            tool_preference,
            CapabilityId::PackagesListAvailable,
        )?;
        crate::packages::check_license_accepted(
            &snapshot.paths.sdk_root,
            policy.license_acceptance,
        )?;
    }

    blocking({
        let root = snapshot.paths.avd_root.clone();
        let user_root = snapshot.paths.user_root.clone();
        let source = (!use_avdmanager).then(|| draft.profile.clone());
        let target = draft.id.clone();
        move || check_name_conflicts(&root, &user_root, source.as_ref(), &target)
    })
    .await?;

    ensure_not_running(
        backend,
        &draft.id,
        snapshot,
        adb_query_timeout,
        cancellation,
    )
    .await?;
    Ok(missing_packages)
}

async fn ensure_not_running(
    backend: &dyn Backend,
    id: &AvdId,
    snapshot: &EnvironmentSnapshot,
    adb_query_timeout: Duration,
    cancellation: &CancellationToken,
) -> Result<(), Error> {
    check_cancelled(cancellation)?;
    if crate::runtime::is_running(backend, snapshot, id, adb_query_timeout, cancellation).await? {
        Err(Error::new(
            ErrorCode::DeviceRunning,
            format!("Android virtual device {id} is running"),
        ))
    } else {
        Ok(())
    }
}

fn validate_image(image: &model::PackageId) -> Result<(), Error> {
    if image.kind != PackageKind::SystemImage {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "device image must be a system image",
        ));
    }
    image.validate().map_err(Error::from)
}

async fn verify_created_device(
    snapshot: &EnvironmentSnapshot,
    draft: &CreateDeviceDraft,
) -> Result<(), Error> {
    let metadata = blocking({
        let root = snapshot.paths.avd_root.clone();
        let user_root = snapshot.paths.user_root.clone();
        let id = draft.id.clone();
        move || avdfs::AvdStore::new(root, user_root).get(&id)
    })
    .await?;
    let display_name = draft
        .display_name
        .as_deref()
        .unwrap_or_else(|| draft.id.as_str());
    let target = draft
        .image
        .api
        .as_deref()
        .map(|api| {
            if api.starts_with("android-") {
                api.to_owned()
            } else {
                format!("android-{api}")
            }
        })
        .unwrap_or_default();
    let expected_directory = snapshot.paths.avd_root.join(format!("{}.avd", draft.id));
    if metadata.directory != expected_directory
        || metadata.display_name.as_deref() != Some(display_name)
        || metadata.profile.as_ref() != Some(&draft.profile)
        || metadata.image.as_ref() != Some(&draft.image)
        || metadata.target.as_deref() != Some(target.as_str())
    {
        return Err(Error::new(
            ErrorCode::Internal,
            format!(
                "created Android virtual device {} failed post-execution verification",
                draft.id
            ),
        ));
    }
    Ok(())
}

async fn compensate(
    events: &mpsc::UnboundedSender<Event>,
    transaction: &Arc<Mutex<Option<avdfs::CreateTransaction>>>,
    avd_root: &Path,
    draft: &CreateDeviceDraft,
    use_avdmanager: bool,
    error: &mut Error,
) {
    let description = "remove the newly created AVD and restore file backups";
    let _ = events.send(Event::CompensationStarted {
        step: "create".into(),
        message: description.into(),
    });
    let outcome = if transaction_has_value(transaction) {
        transaction_action(transaction, avdfs::CreateTransaction::compensate).await
    } else {
        blocking({
            let root = avd_root.to_path_buf();
            let source = if use_avdmanager {
                Ok(draft.id.clone())
            } else {
                model::AvdId::new(draft.profile.as_str()).map_err(Error::from)
            };
            move || source.and_then(|id| avdfs::remove_created_artifacts(&root, &id))
        })
        .await
    };
    let (succeeded, message) = match outcome {
        Ok(()) => (true, "created AVD removed and backups cleaned".into()),
        Err(compensation_error) => (false, compensation_error.message),
    };
    let _ = events.send(Event::CompensationFinished {
        step: "create".into(),
        succeeded,
        message: message.clone(),
    });
    error.compensations.push(CompensationResult {
        step: "create".into(),
        succeeded,
        message,
    });
}

fn check_name_conflicts(
    root: &Path,
    user_root: &Path,
    profile: Option<&model::ProfileId>,
    target: &model::AvdId,
) -> Result<(), Error> {
    let store = avdfs::AvdStore::new(root, user_root);
    if let Some(profile) = profile {
        let profile_id = model::AvdId::new(profile.as_str()).map_err(Error::from)?;
        if store.contains_paths(&profile_id)? {
            return Err(Error::new(
                ErrorCode::NameConflict,
                format!("Android virtual device {profile_id} already exists"),
            ));
        }
    }
    if store.contains_paths(target)? {
        return Err(Error::new(
            ErrorCode::NameConflict,
            format!("Android virtual device {target} already exists"),
        ));
    }
    Ok(())
}

fn has_installed_package(snapshot: &EnvironmentSnapshot, kind: PackageKind) -> bool {
    snapshot
        .installed_packages
        .iter()
        .any(|package| package.installed && package.id.kind == kind)
}

async fn transaction_action<F>(
    transaction: &Arc<Mutex<Option<avdfs::CreateTransaction>>>,
    action: F,
) -> Result<(), Error>
where
    F: FnOnce(&mut avdfs::CreateTransaction) -> Result<(), Error> + Send + 'static,
{
    blocking({
        let transaction = Arc::clone(transaction);
        move || {
            let mut transaction = transaction
                .lock()
                .map_err(|_| Error::new(ErrorCode::Internal, "transaction lock is poisoned"))?;
            let transaction = transaction.as_mut().ok_or_else(|| {
                Error::new(ErrorCode::Internal, "file transaction was not initialized")
            })?;
            action(transaction)
        }
    })
    .await
}

async fn edit_transaction_action<F>(
    transaction: &Arc<Mutex<Option<avdfs::EditTransaction>>>,
    action: F,
) -> Result<(), Error>
where
    F: FnOnce(&mut avdfs::EditTransaction) -> Result<(), Error> + Send + 'static,
{
    blocking({
        let transaction = Arc::clone(transaction);
        move || {
            let mut transaction = transaction
                .lock()
                .map_err(|_| Error::new(ErrorCode::Internal, "transaction lock is poisoned"))?;
            let transaction = transaction.as_mut().ok_or_else(|| {
                Error::new(ErrorCode::Internal, "edit transaction was not initialized")
            })?;
            action(transaction)
        }
    })
    .await
}

async fn move_transaction_action<F>(
    transaction: &Arc<Mutex<Option<avdfs::MoveTransaction>>>,
    action: F,
) -> Result<(), Error>
where
    F: FnOnce(&mut avdfs::MoveTransaction) -> Result<(), Error> + Send + 'static,
{
    blocking({
        let transaction = Arc::clone(transaction);
        move || {
            let mut transaction = transaction
                .lock()
                .map_err(|_| Error::new(ErrorCode::Internal, "transaction lock is poisoned"))?;
            let transaction = transaction.as_mut().ok_or_else(|| {
                Error::new(ErrorCode::Internal, "move transaction was not initialized")
            })?;
            action(transaction)
        }
    })
    .await
}

async fn duplicate_transaction_action<F>(
    transaction: &Arc<Mutex<Option<avdfs::DuplicateTransaction>>>,
    action: F,
) -> Result<(), Error>
where
    F: FnOnce(&mut avdfs::DuplicateTransaction) -> Result<(), Error> + Send + 'static,
{
    blocking({
        let transaction = Arc::clone(transaction);
        move || {
            let mut transaction = transaction
                .lock()
                .map_err(|_| Error::new(ErrorCode::Internal, "transaction lock is poisoned"))?;
            let transaction = transaction.as_mut().ok_or_else(|| {
                Error::new(
                    ErrorCode::Internal,
                    "duplicate transaction was not initialized",
                )
            })?;
            action(transaction)
        }
    })
    .await
}

fn transaction_has_value(transaction: &Arc<Mutex<Option<avdfs::CreateTransaction>>>) -> bool {
    transaction
        .lock()
        .map(|transaction| transaction.is_some())
        .unwrap_or(true)
}

fn lock_keys(draft: &CreateDeviceDraft) -> Vec<String> {
    let mut keys = vec![draft.id.to_string(), draft.profile.to_string()];
    keys.sort();
    keys.dedup();
    keys
}

fn lock_keys_for_create(draft: &CreateDeviceDraft, use_avdmanager: bool) -> Vec<String> {
    if use_avdmanager {
        vec![draft.id.to_string()]
    } else {
        lock_keys(draft)
    }
}

pub(crate) struct ProcessWriteLock {
    entries: Vec<(PathBuf, String)>,
}

impl ProcessWriteLock {
    pub(crate) fn acquire(root: &Path, keys: &[String]) -> Result<Self, Error> {
        let active = ACTIVE_WRITES.get_or_init(|| Mutex::new(HashSet::new()));
        let mut active = active
            .lock()
            .map_err(|_| Error::new(ErrorCode::Internal, "write lock is poisoned"))?;
        let entries = keys
            .iter()
            .map(|key| (root.to_path_buf(), key.clone()))
            .collect::<Vec<_>>();
        if let Some((_, key)) = entries.iter().find(|entry| active.contains(*entry)) {
            return Err(Error::new(
                ErrorCode::PreconditionFailed,
                format!("another write plan holds {key}"),
            ));
        }
        active.extend(entries.iter().cloned());
        Ok(Self { entries })
    }
}

impl Drop for ProcessWriteLock {
    fn drop(&mut self) {
        if let Ok(mut active) = ACTIVE_WRITES
            .get_or_init(|| Mutex::new(HashSet::new()))
            .lock()
        {
            for entry in &self.entries {
                active.remove(entry);
            }
        }
    }
}

pub(crate) struct DirectoryLocks {
    paths: Vec<PathBuf>,
}

impl DirectoryLocks {
    pub(crate) fn acquire(root: &Path, keys: &[String]) -> Result<Self, Error> {
        fs::create_dir_all(root).map_err(|error| io_error("create AVD directory", root, error))?;
        let mut locks = Self { paths: Vec::new() };
        for key in keys {
            let path = lock_path(root, key);
            acquire_lock_file(&path)?;
            locks.paths.push(path);
        }
        Ok(locks)
    }
}

// Lock names must be identical across builds and bindings, so they are derived
// from the AVD identifier rather than from a hash with an unspecified algorithm.
fn lock_path(root: &Path, key: &str) -> PathBuf {
    root.join(format!(".{PRODUCT_NAME}-{key}.lock"))
}

fn acquire_lock_file(path: &Path) -> Result<(), Error> {
    let held = || {
        Error::new(
            ErrorCode::PreconditionFailed,
            format!("another write plan holds directory lock {}", path.display()),
        )
    };
    for _ in 0..2 {
        match OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(mut file) => {
                return writeln!(file, "{}", std::process::id()).map_err(|error| {
                    let _ = fs::remove_file(path);
                    io_error("write AVD directory lock", path, error)
                });
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                if !lock_owner_exited(path) {
                    return Err(held());
                }
                match fs::remove_file(path) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => {
                        return Err(io_error("remove stale AVD directory lock", path, error))
                    }
                }
            }
            Err(error) => return Err(io_error("create AVD directory lock", path, error)),
        }
    }
    Err(held())
}

/// Only a lock whose recorded owner is known to have exited is reclaimed; an
/// unreadable owner or an unsupported platform keeps the lock held.
fn lock_owner_exited(path: &Path) -> bool {
    fs::read_to_string(path)
        .ok()
        .and_then(|contents| contents.trim().parse::<u32>().ok())
        .is_some_and(|pid| matches!(platform::process_exists(pid), Ok(false)))
}

impl Drop for DirectoryLocks {
    fn drop(&mut self) {
        for path in &self.paths {
            let _ = fs::remove_file(path);
        }
    }
}

fn io_error(action: &str, path: &Path, error: io::Error) -> Error {
    Error::new(
        ErrorCode::Internal,
        format!("{action} {}: {error}", path.display()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{BoxFuture, ChildProcess};
    use model::{
        AndroidCliMetrics, CapabilityId, CpuArchitecture, Field, HardwareConfig, Host, Package,
        PackageId, Platform, PlatformPaths, ProfileId, Revision, ToolSource, ToolState, ToolStatus,
        ValueSource,
    };
    use process::CommandSpec;
    use std::{
        sync::atomic::{AtomicU64, Ordering},
        time::Duration,
    };

    static NEXT_ROOT: AtomicU64 = AtomicU64::new(1);

    /// Plan execution never launches or signals processes; only command execution varies.
    macro_rules! no_process_control {
        () => {
            fn spawn_detached(
                &self,
                _spec: CommandSpec,
                _stdout_path: &Path,
                _stderr_path: &Path,
                _cancellation: &CancellationToken,
            ) -> Result<Box<dyn ChildProcess>, Error> {
                unreachable!("plan execution does not launch processes")
            }

            fn process_executable(&self, _pid: u32) -> Result<Option<PathBuf>, Error> {
                Ok(None)
            }

            fn signal(&self, _pid: u32, _signal: platform::ProcessSignal) -> Result<(), Error> {
                unreachable!("plan execution does not signal processes")
            }
        };
    }

    struct FakeBackend {
        malformed_create: bool,
    }

    impl Backend for FakeBackend {
        no_process_control!();

        fn execute<'a>(
            &'a self,
            invocation: drivers::Invocation,
            cancellation: &'a CancellationToken,
            _timeout: Duration,
        ) -> BoxFuture<'a, Result<process::Output, Error>> {
            Box::pin(async move {
                check_cancelled(cancellation)?;
                match invocation.tool {
                    drivers::Tool::Adb => Ok(process::Output {
                        status: Some(0),
                        stdout: "List of devices attached\n\n".into(),
                        stderr: String::new(),
                    }),
                    drivers::Tool::Android => {
                        if invocation.args.iter().any(|argument| argument == "install") {
                            let pkg = invocation.args.last().unwrap();
                            let sdk_root =
                                PathBuf::from(&invocation.environment["ANDROID_SDK_ROOT"]);
                            let pkg_dir = sdk_root.join(pkg);
                            fs::create_dir_all(&pkg_dir).unwrap();
                            fs::write(pkg_dir.join("source.properties"), "Pkg.Revision=1\n")
                                .unwrap();
                            return Ok(process::Output {
                                status: Some(0),
                                stdout: format!("Installed {pkg}\n"),
                                stderr: String::new(),
                            });
                        }
                        if invocation.args.iter().any(|argument| argument == "remove") {
                            let id = model::AvdId::new(invocation.args.last().unwrap()).unwrap();
                            let root = PathBuf::from(&invocation.environment["ANDROID_AVD_HOME"]);
                            avdfs::remove_created_artifacts(&root, &id).unwrap();
                            return Ok(process::Output {
                                status: Some(0),
                                stdout: format!("Successfully removed device '{id}'.\n"),
                                stderr: String::new(),
                            });
                        }
                        let profile = invocation.args.last().unwrap();
                        let root = PathBuf::from(&invocation.environment["ANDROID_AVD_HOME"]);
                        let directory = root.join(format!("{profile}.avd"));
                        fs::create_dir_all(&directory).unwrap();
                        fs::write(
                            root.join(format!("{profile}.ini")),
                            format!(
                                "path={}\npath.rel=avd/{profile}.avd\ntarget=android-36\n",
                                directory.display()
                            ),
                        )
                        .unwrap();
                        if !self.malformed_create {
                            fs::write(
                                directory.join("config.ini"),
                                format!("AvdId=Profile\nhw.device.name={profile}\nunknown=a=b\n"),
                            )
                            .unwrap();
                        }
                        Ok(process::Output {
                            status: Some(0),
                            stdout: "created\n".into(),
                            stderr: String::new(),
                        })
                    }
                    drivers::Tool::AvdManager => {
                        assert_eq!(
                            invocation.environment.get("JAVA_HOME").map(String::as_str),
                            Some("/opt/java/openjdk")
                        );
                        let root = PathBuf::from(&invocation.environment["ANDROID_AVD_HOME"]);
                        if invocation.args.first().map(String::as_str) == Some("delete") {
                            let id = model::AvdId::new(invocation.args.last().unwrap()).unwrap();
                            avdfs::remove_created_artifacts(&root, &id).unwrap();
                            return Ok(process::Output {
                                status: Some(0),
                                stdout: format!("\nAVD '{id}' deleted."),
                                stderr: String::new(),
                            });
                        }
                        let name = invocation
                            .args
                            .windows(2)
                            .find_map(|pair| (pair[0] == "-n").then(|| pair[1].as_str()))
                            .unwrap();
                        let profile = invocation
                            .args
                            .windows(2)
                            .find_map(|pair| (pair[0] == "-d").then(|| pair[1].as_str()))
                            .unwrap();
                        let directory = invocation
                            .args
                            .windows(2)
                            .find_map(|pair| (pair[0] == "-p").then(|| PathBuf::from(&pair[1])))
                            .unwrap();
                        fs::create_dir_all(&directory).unwrap();
                        fs::write(
                            root.join(format!("{name}.ini")),
                            format!(
                                "avd.ini.encoding=UTF-8\npath={}\ntarget=android-36\n",
                                directory.display()
                            ),
                        )
                        .unwrap();
                        if !self.malformed_create {
                            fs::write(
                                directory.join("config.ini"),
                                format!("avd.id=<build>\nhw.device.name={profile}\nunknown=a=b\n"),
                            )
                            .unwrap();
                        }
                        Ok(process::Output {
                            status: Some(0),
                            stdout: "Auto-selecting single ABI arm64-v8a\n".into(),
                            stderr: String::new(),
                        })
                    }
                    _ => unreachable!(),
                }
            })
        }
    }

    struct CancellingBackend {
        create_started: Arc<tokio::sync::Notify>,
    }

    impl Backend for CancellingBackend {
        no_process_control!();

        fn execute<'a>(
            &'a self,
            invocation: drivers::Invocation,
            cancellation: &'a CancellationToken,
            _timeout: Duration,
        ) -> BoxFuture<'a, Result<process::Output, Error>> {
            Box::pin(async move {
                if invocation.tool == drivers::Tool::Adb {
                    return Ok(process::Output {
                        status: Some(0),
                        stdout: "List of devices attached\n\n".into(),
                        stderr: String::new(),
                    });
                }
                let profile = invocation.args.last().unwrap();
                let root = PathBuf::from(&invocation.environment["ANDROID_AVD_HOME"]);
                let directory = root.join(format!("{profile}.avd"));
                fs::create_dir_all(&directory).unwrap();
                fs::write(
                    root.join(format!("{profile}.ini")),
                    format!("path={}\n", directory.display()),
                )
                .unwrap();
                fs::write(directory.join("config.ini"), "AvdId=Profile\n").unwrap();
                self.create_started.notify_one();
                cancellation.cancelled().await;
                Err(Error::new(ErrorCode::Cancelled, "command cancelled"))
            })
        }
    }

    fn temp_root(suffix: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "{}{}_{}_{suffix}",
            model::test_avd_prefix(),
            std::process::id(),
            NEXT_ROOT.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn draft(suffix: &str) -> CreateDeviceDraft {
        CreateDeviceDraft {
            id: model::AvdId::new(format!("{}{suffix}", model::test_avd_prefix())).unwrap(),
            profile: ProfileId::new(format!("{}profile_{suffix}", model::test_avd_prefix()))
                .unwrap(),
            image: PackageId {
                kind: PackageKind::SystemImage,
                api: Some("36".into()),
                tag: Some("google_apis".into()),
                abi: Some("arm64-v8a".into()),
                qualifier: None,
            },
            display_name: Some("Test Phone".into()),
            hardware: HardwareConfig::default(),
        }
    }

    fn snapshot(root: &Path, image: &PackageId) -> EnvironmentSnapshot {
        let sdk_root = root.join("sdk");
        fs::create_dir_all(sdk_root.join(image.render_slash())).unwrap();
        let packages = [
            PackageId {
                kind: PackageKind::Emulator,
                api: None,
                tag: None,
                abi: None,
                qualifier: None,
            },
            PackageId {
                kind: PackageKind::PlatformTools,
                api: None,
                tag: None,
                abi: None,
                qualifier: None,
            },
            image.clone(),
        ]
        .into_iter()
        .map(|id| Package {
            id,
            revision: Field::present(Revision {
                components: vec![1],
                suffix: None,
            }),
            installed: true,
        })
        .collect();
        EnvironmentSnapshot {
            host: Host {
                platform: Platform::MacOs,
                architecture: CpuArchitecture::Arm64,
                android_abi: Field::present("arm64-v8a".into()),
                supported: true,
            },
            acceleration: model::AccelerationStatus::available(model::AccelerationBackend::Hvf),
            paths: PlatformPaths {
                sdk_root,
                user_root: root.join("user"),
                avd_root: root.join("user/avd"),
                runtime_root: root.join("runtime"),
                data_root: root.join("data"),
            },
            sdk_root_source: ValueSource::CallerOverride,
            environment: Vec::new(),
            tools: ["android", "adb", "emulator"]
                .into_iter()
                .map(|name| ToolStatus {
                    name: name.into(),
                    path: Some(PathBuf::from(name)),
                    version: Field::Unavailable,
                    state: ToolState::Available,
                    source: Some(ToolSource::SearchPath),
                    package: None,
                    reasons: Vec::new(),
                    diagnostic: None,
                })
                .collect(),
            legacy_tools: Vec::new(),
            installed_packages: packages,
            incomplete_plans: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    #[tokio::test]
    async fn executes_create_steps_and_emits_events() {
        let root = temp_root("success");
        let draft = draft("success");
        let snapshot = snapshot(&root, &draft.image);
        let (events, mut receiver) = mpsc::unbounded_channel();
        let result = execute_create_with_backend(
            "operation-success".into(),
            draft.clone(),
            snapshot.clone(),
            AndroidCliMetrics::Inherit,
            events,
            CancellationToken::new(),
            Arc::new(FakeBackend {
                malformed_create: false,
            }),
        )
        .await
        .unwrap();

        assert_eq!(
            result,
            OperationResult::PlanCompleted {
                plan_id: format!("create:{}", draft.id)
            }
        );
        let config = fs::read_to_string(
            snapshot
                .paths
                .avd_root
                .join(format!("{}.avd/config.ini", draft.id)),
        )
        .unwrap();
        assert!(config.contains(&format!("AvdId={}", draft.id)));
        assert!(config.contains("unknown=a=b"));
        assert!(config.contains("image.sysdir.1=system-images/android-36/google_apis/arm64-v8a/"));
        assert!(config.contains("avd.ini.displayname=Test Phone"));
        let collected = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
        assert_eq!(
            collected
                .iter()
                .filter(|event| matches!(event, Event::StepFinished { .. }))
                .count(),
            4
        );
        assert!(!snapshot
            .paths
            .data_root
            .join("backups/operation-success")
            .exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn compensates_a_created_avd_when_file_preparation_fails() {
        let root = temp_root("compensation");
        let draft = draft("compensation");
        let snapshot = snapshot(&root, &draft.image);
        let (events, mut receiver) = mpsc::unbounded_channel();
        let error = execute_create_with_backend(
            "operation-compensation".into(),
            draft.clone(),
            snapshot.clone(),
            AndroidCliMetrics::Inherit,
            events,
            CancellationToken::new(),
            Arc::new(FakeBackend {
                malformed_create: true,
            }),
        )
        .await
        .unwrap_err();

        assert_eq!(error.failed_step.as_deref(), Some("rename"));
        assert_eq!(error.compensations.len(), 1);
        assert!(error.compensations[0].succeeded);
        let profile = model::AvdId::new(draft.profile.as_str()).unwrap();
        assert!(
            !avdfs::AvdStore::new(&snapshot.paths.avd_root, &snapshot.paths.user_root)
                .contains_paths(&profile)
                .unwrap()
        );
        assert!(
            std::iter::from_fn(|| receiver.try_recv().ok()).any(|event| {
                matches!(
                    event,
                    Event::CompensationFinished {
                        succeeded: true,
                        ..
                    }
                )
            })
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn preflight_failure_does_not_create_an_avd() {
        let root = temp_root("preflight");
        let draft = draft("preflight");
        let mut snapshot = snapshot(&root, &draft.image);
        snapshot
            .installed_packages
            .retain(|package| package.id != draft.image);
        let (events, _receiver) = mpsc::unbounded_channel();
        let error = execute_create_with_backend(
            "operation-preflight".into(),
            draft,
            snapshot.clone(),
            AndroidCliMetrics::Inherit,
            events,
            CancellationToken::new(),
            Arc::new(FakeBackend {
                malformed_create: false,
            }),
        )
        .await
        .unwrap_err();

        assert_eq!(error.code, ErrorCode::PackageNotFound);
        assert!(!snapshot.paths.avd_root.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn rejects_a_separate_avd_home_before_android_cli_runs() {
        let root = temp_root("separate-avd-home");
        let draft = draft("separate_avd_home");
        let mut snapshot = snapshot(&root, &draft.image);
        snapshot.paths.avd_root = root.join("separate-avd");
        let (events, _receiver) = mpsc::unbounded_channel();

        let error = execute_create_with_backend(
            "operation-separate-avd-home".into(),
            draft,
            snapshot.clone(),
            AndroidCliMetrics::Inherit,
            events,
            CancellationToken::new(),
            Arc::new(FakeBackend {
                malformed_create: false,
            }),
        )
        .await
        .unwrap_err();

        assert_eq!(error.code, ErrorCode::CapabilityUnavailable);
        assert!(!snapshot.paths.avd_root.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn deletes_a_stopped_device_and_verifies_artifacts_are_gone() {
        let root = temp_root("delete");
        let draft = draft("delete");
        let snapshot = snapshot(&root, &draft.image);
        let directory = snapshot.paths.avd_root.join(format!("{}.avd", draft.id));
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            snapshot.paths.avd_root.join(format!("{}.ini", draft.id)),
            format!("path={}\ntarget=android-36\n", directory.display()),
        )
        .unwrap();
        fs::write(directory.join("config.ini"), "target=android-36\n").unwrap();
        let (events, mut receiver) = mpsc::unbounded_channel();

        let result = execute_delete_with_backend(
            draft.id.clone(),
            snapshot.clone(),
            ExecutionOptions::default(),
            events,
            CancellationToken::new(),
            Arc::new(FakeBackend {
                malformed_create: false,
            }),
        )
        .await
        .unwrap();

        assert_eq!(
            result,
            OperationResult::DeviceDeleted {
                id: draft.id.clone()
            }
        );
        assert!(
            !avdfs::AvdStore::new(&snapshot.paths.avd_root, &snapshot.paths.user_root)
                .contains_paths(&draft.id)
                .unwrap()
        );
        assert!(std::iter::from_fn(|| receiver.try_recv().ok())
            .any(|event| matches!(event, Event::StepFinished { step, .. } if step == "delete")));
        fs::remove_dir_all(root).unwrap();
    }

    fn spawn_exited_pid() -> Option<u32> {
        platform::process_exists(std::process::id()).ok()?;
        let mut exited = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--help")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        exited.wait().unwrap();
        Some(exited.id())
    }

    #[test]
    fn directory_locks_use_stable_names_and_reclaim_locks_of_exited_owners() {
        let root = temp_root("locks");
        let key = format!("{}lock", model::test_avd_prefix());
        let path = lock_path(&root, &key);
        assert_eq!(
            path.file_name().unwrap().to_str().unwrap(),
            format!(".{PRODUCT_NAME}-{key}.lock")
        );

        let held = DirectoryLocks::acquire(&root, std::slice::from_ref(&key)).unwrap();
        assert_eq!(
            DirectoryLocks::acquire(&root, std::slice::from_ref(&key))
                .err()
                .unwrap()
                .code,
            ErrorCode::PreconditionFailed
        );
        drop(held);
        assert!(!path.exists());

        if let Some(dead_pid) = spawn_exited_pid() {
            fs::write(&path, format!("{dead_pid}\n")).unwrap();
            let reclaimed = DirectoryLocks::acquire(&root, std::slice::from_ref(&key)).unwrap();
            assert_eq!(
                fs::read_to_string(&path).unwrap().trim(),
                std::process::id().to_string()
            );
            drop(reclaimed);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn cancellation_during_create_removes_partial_artifacts() {
        let root = temp_root("cancel");
        let draft = draft("cancel");
        let snapshot = snapshot(&root, &draft.image);
        let cancellation = CancellationToken::new();
        let cancellation_for_task = cancellation.clone();
        let create_started = Arc::new(tokio::sync::Notify::new());
        let backend = Arc::new(CancellingBackend {
            create_started: Arc::clone(&create_started),
        });
        let (events, _receiver) = mpsc::unbounded_channel();
        let draft_for_task = draft.clone();
        let snapshot_for_task = snapshot.clone();
        let task = tokio::spawn(async move {
            execute_create_with_backend(
                "operation-cancel".into(),
                draft_for_task,
                snapshot_for_task,
                AndroidCliMetrics::Inherit,
                events,
                cancellation_for_task,
                backend,
            )
            .await
        });
        create_started.notified().await;
        cancellation.cancel();
        let error = task.await.unwrap().unwrap_err();

        assert_eq!(error.code, ErrorCode::Cancelled);
        assert_eq!(error.failed_step.as_deref(), Some("create"));
        assert!(error.compensations[0].succeeded);
        let profile = model::AvdId::new(draft.profile.as_str()).unwrap();
        assert!(
            !avdfs::AvdStore::new(&snapshot.paths.avd_root, &snapshot.paths.user_root)
                .contains_paths(&profile)
                .unwrap()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn executes_create_with_custom_hardware_and_edit_move_duplicate_plans() {
        let root = temp_root("all-plans");
        let mut create_draft = draft("custom_hw");
        create_draft.hardware = HardwareConfig {
            ram_mib: Some(4096),
            cpu_count: Some(6),
            screen_width: Some(1600),
            screen_height: Some(900),
            screen_density: Some(280),
            orientation: Some(model::ScreenOrientation::Landscape),
            storage_mib: Some(8192),
            sdcard_mib: Some(512),
            vm_heap_mib: Some(384),
            gpu_mode: Some(model::GpuMode::Host),
            device_frame: Some(false),
        };
        let snapshot = snapshot(&root, &create_draft.image);
        let (events, _rx) = mpsc::unbounded_channel();
        let backend: Arc<dyn Backend> = Arc::new(FakeBackend {
            malformed_create: false,
        });

        execute_create_with_backend(
            "op-create-hw".into(),
            create_draft.clone(),
            snapshot.clone(),
            AndroidCliMetrics::Inherit,
            events,
            CancellationToken::new(),
            Arc::clone(&backend),
        )
        .await
        .unwrap();

        let config_path = snapshot
            .paths
            .avd_root
            .join(format!("{}.avd/config.ini", create_draft.id));
        let config_text = fs::read_to_string(&config_path).unwrap();
        assert!(config_text.contains("hw.ramSize=4096"));
        assert!(config_text.contains("hw.lcd.density=280"));
        assert!(config_text.contains("disk.dataPartition.size=8192M"));
        assert!(config_text.contains("hw.gpu.mode=host"));

        // Edit plan
        let (events, _rx) = mpsc::unbounded_channel();
        execute_edit_with_backend(
            "op-edit".into(),
            EditDeviceDraft {
                id: create_draft.id.clone(),
                display_name: Some("Edited Display".into()),
                hardware: HardwareConfig {
                    ram_mib: Some(8192),
                    ..HardwareConfig::default()
                },
                default_boot: Some(model::DefaultBootMode::Cold),
            },
            snapshot.clone(),
            events,
            CancellationToken::new(),
            Arc::clone(&backend),
        )
        .await
        .unwrap();
        let edited_config = fs::read_to_string(&config_path).unwrap();
        assert!(edited_config.contains("avd.ini.displayname=Edited Display"));
        assert!(edited_config.contains("hw.ramSize=8192"));
        assert!(edited_config.contains("fastboot.forceColdBoot=yes"));

        // Duplicate plan
        let clone_id = model::AvdId::new(format!("{}cloned", model::test_avd_prefix())).unwrap();
        fs::write(
            snapshot
                .paths
                .avd_root
                .join(format!("{}.avd/multiinstance.lock", create_draft.id)),
            "123",
        )
        .unwrap();
        let (events, _rx) = mpsc::unbounded_channel();
        execute_duplicate_with_backend(
            DuplicateDeviceDraft {
                source_id: create_draft.id.clone(),
                target_id: clone_id.clone(),
                display_name: Some("Cloned Phone".into()),
            },
            snapshot.clone(),
            events,
            CancellationToken::new(),
            Arc::clone(&backend),
        )
        .await
        .unwrap();
        let clone_dir = snapshot.paths.avd_root.join(format!("{clone_id}.avd"));
        assert!(clone_dir.join("config.ini").is_file());
        assert!(!clone_dir.join("multiinstance.lock").exists());

        // Move plan (rename + relocate)
        let moved_id = model::AvdId::new(format!("{}moved", model::test_avd_prefix())).unwrap();
        let custom_dir = root.join("relocated/moved.avd");
        let (events, _rx) = mpsc::unbounded_channel();
        execute_move_with_backend(
            "op-move".into(),
            MoveDeviceDraft {
                id: clone_id.clone(),
                new_id: Some(moved_id.clone()),
                target_directory: Some(custom_dir.clone()),
            },
            snapshot.clone(),
            events,
            CancellationToken::new(),
            Arc::clone(&backend),
        )
        .await
        .unwrap();
        let moved_meta = avdfs::AvdStore::new(&snapshot.paths.avd_root, &snapshot.paths.user_root)
            .get(&moved_id)
            .unwrap();
        assert_eq!(moved_meta.directory, custom_dir);

        // Delete relocated AVD and verify custom directory is also removed
        let (events, _rx) = mpsc::unbounded_channel();
        execute_delete_with_backend(
            moved_id.clone(),
            snapshot.clone(),
            ExecutionOptions::default(),
            events,
            CancellationToken::new(),
            Arc::clone(&backend),
        )
        .await
        .unwrap();
        assert!(!custom_dir.exists());

        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn caller_custom_steps_and_interrupted_plan_journal_recovery() {
        let root = temp_root("custom-and-recovery");
        let create_draft = draft("custom");
        let snapshot = snapshot(&root, &create_draft.image);
        let backend: Arc<dyn Backend> = Arc::new(FakeBackend {
            malformed_create: false,
        });

        // 1. Failing caller_custom step triggers full compensation without emitting StepFinished
        let custom_step = PlanStep {
            id: "failing_hook".into(),
            kind: model::PlanStepKind::CallerCustom,
            description: "run caller hook".into(),
            compensation: None,
        };
        let (events, mut rx) = mpsc::unbounded_channel();
        let err = execute_create_with_context(
            "op-custom-fail".into(),
            create_draft.clone(),
            CustomStepContext {
                steps: vec![custom_step],
                runner: Some(Arc::new(|_step| {
                    Err(Error::new(ErrorCode::Internal, "custom hook failed"))
                })),
            },
            snapshot.clone(),
            ExecutionOptions::default(),
            events,
            CancellationToken::new(),
            Arc::clone(&backend),
        )
        .await
        .unwrap_err();
        assert_eq!(err.failed_step.as_deref(), Some("failing_hook"));
        assert!(err.compensations[0].succeeded);
        let emitted = std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
        assert!(emitted
            .iter()
            .any(|e| matches!(e, Event::StepStarted { step, .. } if step == "failing_hook")));
        assert!(!emitted
            .iter()
            .any(|e| matches!(e, Event::StepFinished { step, .. } if step == "failing_hook")));
        assert!(
            !avdfs::AvdStore::new(&snapshot.paths.avd_root, &snapshot.paths.user_root)
                .contains_paths(&create_draft.id)
                .unwrap()
        );
        assert!(!snapshot
            .paths
            .data_root
            .join("plans/op-custom-fail.json")
            .exists());

        // 2. Simulate an interrupted plan left by an exited process
        if let Some(dead_pid) = spawn_exited_pid() {
            let partial_dir = snapshot
                .paths
                .avd_root
                .join(format!("{}.avd", create_draft.id));
            fs::create_dir_all(&partial_dir).unwrap();
            fs::write(
                snapshot
                    .paths
                    .avd_root
                    .join(format!("{}.ini", create_draft.id)),
                format!("path={}\n", partial_dir.display()),
            )
            .unwrap();
            let custom_crashed_backup = root.join("crashed-custom-backups/op-crashed");
            fs::create_dir_all(&custom_crashed_backup).unwrap();
            fs::write(custom_crashed_backup.join("index.ini"), "path=/tmp\n").unwrap();
            let plans_dir = snapshot.paths.data_root.join("plans");
            fs::create_dir_all(&plans_dir).unwrap();
            let interrupted = IncompletePlan {
                operation_id: "op-crashed".into(),
                owner_pid: dead_pid,
                plan_id: format!("create:{}", create_draft.id),
                kind: PlanKind::CreateDevice,
                intent: PlanIntent::CreateDevice {
                    draft: create_draft.clone(),
                },
                completed_steps: vec!["create".into(), "rename".into()],
                backup_root: Some(custom_crashed_backup.clone()),
            };
            fs::write(
                plans_dir.join("op-crashed.json"),
                serde_json::to_string(&interrupted).unwrap(),
            )
            .unwrap();

            // Holding the device directory lock prevents concurrent recovery and sets failed_step
            let held =
                DirectoryLocks::acquire(&snapshot.paths.avd_root, &[create_draft.id.to_string()])
                    .unwrap();
            let (events, _rx) = mpsc::unbounded_channel();
            let lock_err = execute_recover_plans_with_backend(
                snapshot.clone(),
                ExecutionOptions::default(),
                events,
                CancellationToken::new(),
                Arc::clone(&backend),
            )
            .await
            .unwrap_err();
            assert_eq!(lock_err.code, ErrorCode::PreconditionFailed);
            assert_eq!(lock_err.failed_step.as_deref(), Some("op-crashed"));
            drop(held);

            let (events, _rx) = mpsc::unbounded_channel();
            let recovered = execute_recover_plans_with_backend(
                snapshot.clone(),
                ExecutionOptions::default(),
                events,
                CancellationToken::new(),
                Arc::clone(&backend),
            )
            .await
            .unwrap();
            assert_eq!(
                recovered,
                OperationResult::PlansRecovered {
                    operation_ids: vec!["op-crashed".into()],
                }
            );
            assert!(!plans_dir.join("op-crashed.json").exists());
            assert!(!custom_crashed_backup.exists());
            assert!(
                !avdfs::AvdStore::new(&snapshot.paths.avd_root, &snapshot.paths.user_root)
                    .contains_paths(&create_draft.id)
                    .unwrap()
            );
        }

        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn implicit_install_file_operations_backup_dir_and_missing_image_remedies() {
        let root = temp_root("policy-and-backups");
        let create_draft = draft("implicit");
        let mut snapshot = snapshot(&root, &create_draft.image);
        // Remove the system image from both snapshot and disk
        snapshot
            .installed_packages
            .retain(|package| package.id != create_draft.image);
        fs::remove_dir_all(
            snapshot
                .paths
                .sdk_root
                .join(create_draft.image.render_slash()),
        )
        .unwrap();

        let backend: Arc<dyn Backend> = Arc::new(FakeBackend {
            malformed_create: false,
        });

        // 1. Default policy (implicit_install = false) fails with PackageNotFound and LibraryOperation remedy
        let missing_err = execute_create_with_context(
            "op-missing-img".into(),
            create_draft.clone(),
            CustomStepContext::default(),
            snapshot.clone(),
            ExecutionOptions::default(),
            mpsc::unbounded_channel().0,
            CancellationToken::new(),
            Arc::clone(&backend),
        )
        .await
        .unwrap_err();
        assert_eq!(missing_err.code, ErrorCode::PackageNotFound);
        assert_eq!(missing_err.reasons.len(), 1);
        assert_eq!(
            missing_err.reasons[0].remedies[0].kind,
            model::RemedyKind::LibraryOperation
        );
        assert_eq!(
            missing_err.reasons[0].remedies[0].operation,
            Some(CapabilityId::PackagesInstall)
        );

        // 2. implicit_install = true with license_acceptance = Never fails when license is missing
        let mut implicit_options = ExecutionOptions::default();
        implicit_options.policy.implicit_install = true;
        let license_err = execute_create_with_context(
            "op-implicit-no-license".into(),
            create_draft.clone(),
            CustomStepContext::default(),
            snapshot.clone(),
            implicit_options.clone(),
            mpsc::unbounded_channel().0,
            CancellationToken::new(),
            Arc::clone(&backend),
        )
        .await
        .unwrap_err();
        assert_eq!(license_err.code, ErrorCode::PreconditionFailed);
        assert!(!license_err.reasons.is_empty());

        // 3. implicit_install = true with license_acceptance = Allow and custom backup_dir installs image and creates AVD
        let custom_backups = root.join("custom-backups");
        implicit_options.policy.license_acceptance = model::LicenseAcceptance::Allow;
        implicit_options.backup_dir = Some(custom_backups.clone());
        let created = execute_create_with_context(
            "op-implicit-allow".into(),
            create_draft.clone(),
            CustomStepContext::default(),
            snapshot.clone(),
            implicit_options,
            mpsc::unbounded_channel().0,
            CancellationToken::new(),
            Arc::clone(&backend),
        )
        .await
        .unwrap();
        assert_eq!(
            created,
            OperationResult::PlanCompleted {
                plan_id: format!("create:{}", create_draft.id)
            }
        );
        assert!(snapshot
            .paths
            .sdk_root
            .join(create_draft.image.render_slash())
            .is_dir());
        assert!(!custom_backups.join("op-implicit-allow").exists());

        // 4. file_operations = false rejects plan execution and recovery
        let mut no_file_ops = ExecutionOptions::default();
        no_file_ops.policy.file_operations = false;
        let file_err = execute_edit_with_context(
            "op-no-files".into(),
            EditDeviceDraft {
                id: create_draft.id.clone(),
                display_name: Some("Blocked".into()),
                hardware: HardwareConfig::default(),
                default_boot: None,
            },
            CustomStepContext::default(),
            snapshot.clone(),
            no_file_ops.clone(),
            mpsc::unbounded_channel().0,
            CancellationToken::new(),
            Arc::clone(&backend),
        )
        .await
        .unwrap_err();
        assert_eq!(file_err.code, ErrorCode::PreconditionFailed);

        let recover_err = execute_recover_plans_with_backend(
            snapshot,
            no_file_ops,
            mpsc::unbounded_channel().0,
            CancellationToken::new(),
            backend,
        )
        .await
        .unwrap_err();
        assert_eq!(recover_err.code, ErrorCode::PreconditionFailed);

        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn avdmanager_creates_and_deletes_directly_in_separate_avd_home_without_profile_conflict()
    {
        let root = temp_root("avdmanager-create");
        let create_draft = draft("direct");
        let mut snapshot = snapshot(&root, &create_draft.image);
        snapshot.paths.avd_root = root.join("separate-avd-home");
        snapshot.environment.push(model::EnvironmentValue {
            name: "JAVA_HOME".into(),
            value: "/opt/java/openjdk".into(),
            source: ValueSource::ProcessEnvironment,
        });
        snapshot.tools.push(ToolStatus {
            name: "avdmanager".into(),
            path: Some(PathBuf::from("/sdk/cmdline-tools/23.0/bin/avdmanager")),
            version: Field::Unavailable,
            state: ToolState::Available,
            source: Some(ToolSource::SdkPackage),
            package: None,
            reasons: Vec::new(),
            diagnostic: None,
        });

        // Pre-populate an AVD whose ID equals draft.profile to verify avdmanager does not collide with it
        let existing_profile_dir = snapshot
            .paths
            .avd_root
            .join(format!("{}.avd", create_draft.profile));
        fs::create_dir_all(&existing_profile_dir).unwrap();
        fs::write(
            snapshot
                .paths
                .avd_root
                .join(format!("{}.ini", create_draft.profile)),
            format!(
                "path={}\ntarget=android-36\n",
                existing_profile_dir.display()
            ),
        )
        .unwrap();
        fs::write(existing_profile_dir.join("config.ini"), "AvdId=existing\n").unwrap();

        let backend: Arc<dyn Backend> = Arc::new(FakeBackend {
            malformed_create: false,
        });
        let (events, _rx) = mpsc::unbounded_channel();
        let created = execute_create_with_backend(
            "op-avdmanager-create".into(),
            create_draft.clone(),
            snapshot.clone(),
            AndroidCliMetrics::Inherit,
            events,
            CancellationToken::new(),
            Arc::clone(&backend),
        )
        .await
        .unwrap();
        assert_eq!(
            created,
            OperationResult::PlanCompleted {
                plan_id: format!("create:{}", create_draft.id)
            }
        );

        let store = avdfs::AvdStore::new(&snapshot.paths.avd_root, &snapshot.paths.user_root);
        let metadata = store.get(&create_draft.id).unwrap();
        assert_eq!(
            metadata.directory,
            snapshot
                .paths
                .avd_root
                .join(format!("{}.avd", create_draft.id))
        );
        // Existing profile-named AVD remains intact
        assert!(existing_profile_dir.join("config.ini").is_file());

        let (events, _rx) = mpsc::unbounded_channel();
        let deleted = execute_delete_with_backend(
            create_draft.id.clone(),
            snapshot.clone(),
            ExecutionOptions::default(),
            events,
            CancellationToken::new(),
            Arc::clone(&backend),
        )
        .await
        .unwrap();
        assert_eq!(
            deleted,
            OperationResult::DeviceDeleted {
                id: create_draft.id.clone()
            }
        );
        assert!(!store.contains_paths(&create_draft.id).unwrap());

        // Interrupted avdmanager create recovery must not delete the pre-existing profile-named AVD
        if let Some(dead_pid) = spawn_exited_pid() {
            let partial_target_dir = snapshot
                .paths
                .avd_root
                .join(format!("{}.avd", create_draft.id));
            fs::create_dir_all(&partial_target_dir).unwrap();
            fs::write(
                snapshot
                    .paths
                    .avd_root
                    .join(format!("{}.ini", create_draft.id)),
                format!("path={}\n", partial_target_dir.display()),
            )
            .unwrap();
            let plans_dir = snapshot.paths.data_root.join("plans");
            fs::create_dir_all(&plans_dir).unwrap();
            let interrupted = IncompletePlan {
                operation_id: "op-avdmanager-crashed".into(),
                owner_pid: dead_pid,
                plan_id: format!("create:{}", create_draft.id),
                kind: PlanKind::CreateDevice,
                intent: PlanIntent::CreateDevice {
                    draft: create_draft.clone(),
                },
                completed_steps: vec!["create".into()],
                backup_root: None,
            };
            fs::write(
                plans_dir.join("op-avdmanager-crashed.json"),
                serde_json::to_string(&interrupted).unwrap(),
            )
            .unwrap();

            let (events, _rx) = mpsc::unbounded_channel();
            let recovered = execute_recover_plans_with_backend(
                snapshot.clone(),
                ExecutionOptions::default(),
                events,
                CancellationToken::new(),
                Arc::clone(&backend),
            )
            .await
            .unwrap();
            assert_eq!(
                recovered,
                OperationResult::PlansRecovered {
                    operation_ids: vec!["op-avdmanager-crashed".into()],
                }
            );
            assert!(!store.contains_paths(&create_draft.id).unwrap());
            assert!(existing_profile_dir.join("config.ini").is_file());
        }

        // Preflight rejects implicit_install when no package installation tool (android or sdkmanager) is available
        let mut no_pkg_tool_snapshot = snapshot.clone();
        no_pkg_tool_snapshot
            .tools
            .retain(|tool| tool.name != "android" && tool.name != "sdkmanager");
        no_pkg_tool_snapshot
            .installed_packages
            .retain(|package| package.id != create_draft.image);
        fs::remove_dir_all(
            no_pkg_tool_snapshot
                .paths
                .sdk_root
                .join(create_draft.image.render_slash()),
        )
        .unwrap();
        let mut implicit_opts = ExecutionOptions::default();
        implicit_opts.policy.implicit_install = true;
        implicit_opts.policy.license_acceptance = model::LicenseAcceptance::Allow;
        let preflight_err = execute_create_with_context(
            "op-implicit-no-pkg-tool".into(),
            create_draft,
            CustomStepContext::default(),
            no_pkg_tool_snapshot,
            implicit_opts,
            mpsc::unbounded_channel().0,
            CancellationToken::new(),
            backend,
        )
        .await
        .unwrap_err();
        assert_eq!(preflight_err.code, ErrorCode::CapabilityUnavailable);

        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn delete_device_cleans_up_corrupted_index_when_file_operations_allowed() {
        struct RejectingDeleteBackend;

        impl Backend for RejectingDeleteBackend {
            no_process_control!();

            fn execute<'a>(
                &'a self,
                invocation: drivers::Invocation,
                cancellation: &'a CancellationToken,
                _timeout: Duration,
            ) -> BoxFuture<'a, Result<process::Output, Error>> {
                Box::pin(async move {
                    check_cancelled(cancellation)?;
                    match invocation.tool {
                        drivers::Tool::Adb => Ok(process::Output {
                            status: Some(0),
                            stdout: "List of devices attached\n\n".into(),
                            stderr: String::new(),
                        }),
                        _ => Ok(process::Output {
                            status: Some(0),
                            stdout: String::new(),
                            stderr: "Device broken doesn't exist\n".into(),
                        }),
                    }
                })
            }
        }

        let root = temp_root("delete-corrupt");
        let draft = draft("delete_corrupt");
        let snapshot = snapshot(&root, &draft.image);
        fs::create_dir_all(&snapshot.paths.avd_root).unwrap();
        let corrupt_ini = snapshot.paths.avd_root.join(format!("{}.ini", draft.id));
        let orphan_dir = snapshot.paths.avd_root.join(format!("{}.avd", draft.id));
        let relocated_dir = root.join("relocated_corrupt.avd");
        let log_dir = snapshot
            .paths
            .data_root
            .join("logs")
            .join(draft.id.as_str());
        fs::create_dir_all(relocated_dir.join("config.ini")).unwrap();
        fs::write(
            &corrupt_ini,
            format!("path={}\ntarget=android-36\n", relocated_dir.display()),
        )
        .unwrap();
        fs::create_dir_all(&orphan_dir).unwrap();
        fs::create_dir_all(&log_dir).unwrap();
        fs::write(log_dir.join("stdout.log"), "old log\n").unwrap();

        let result = execute_delete_with_backend(
            draft.id.clone(),
            snapshot,
            ExecutionOptions::default(),
            mpsc::unbounded_channel().0,
            CancellationToken::new(),
            Arc::new(RejectingDeleteBackend),
        )
        .await
        .unwrap();
        assert_eq!(result, OperationResult::DeviceDeleted { id: draft.id });
        assert!(!corrupt_ini.exists());
        assert!(!orphan_dir.exists());
        assert!(!relocated_dir.exists());
        assert!(!log_dir.exists());

        fs::remove_dir_all(root).unwrap();
    }
}
