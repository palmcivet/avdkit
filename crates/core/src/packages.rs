use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use model::{
    AndroidCliMetrics, CapabilityId, EnvironmentSnapshot, Error, ErrorCode, Event,
    ImplementationId, LicenseAcceptance, OperationResult, Package, PackageFilter, PackageId,
    Policy, Reason, ReasonCode, ToolPreference,
};
use process::CancellationToken;
use tokio::{sync::mpsc, time::sleep};

use crate::{
    backend::{blocking, tool_path, Backend, RealBackend},
    executor::{DirectoryLocks, ProcessWriteLock},
    operation::{check_cancelled, failed_step as failed, finish_step, start_step},
    routing::Router,
};

const PACKAGE_LOCK_KEY: &str = "sdk_packages";
const PROGRESS_POLL_INTERVAL: Duration = Duration::from_millis(150);
const SDKMANAGER_AUTO_ACCEPT_STDIN: &str = "y\ny\ny\ny\ny\ny\ny\ny\ny\ny\n";

#[derive(Debug, Clone)]
pub(crate) enum PackageTool {
    AndroidCli(PathBuf),
    SdkManager(PathBuf),
}

pub(crate) fn select_package_tool(
    snapshot: &EnvironmentSnapshot,
    policy: &Policy,
    preference: &ToolPreference,
    capability: CapabilityId,
) -> Result<PackageTool, Error> {
    let implementation = Router::with_config(policy, preference).select(capability, snapshot)?;
    package_tool_for_implementation(snapshot, implementation)
}

fn package_tool_for_implementation(
    snapshot: &EnvironmentSnapshot,
    implementation: ImplementationId,
) -> Result<PackageTool, Error> {
    match implementation {
        ImplementationId::SdkManager => Ok(PackageTool::SdkManager(tool_path(
            snapshot,
            &snapshot.tool_names.sdkmanager,
        )?)),
        ImplementationId::AndroidCli => Ok(PackageTool::AndroidCli(tool_path(
            snapshot,
            &snapshot.tool_names.android,
        )?)),
        other => Err(Error::not_implemented(other.as_str())),
    }
}

pub(crate) async fn list_available(
    snapshot: &EnvironmentSnapshot,
    implementation: ImplementationId,
    metrics: AndroidCliMetrics,
    command_timeout: Duration,
    filter: &PackageFilter,
) -> Result<Vec<Package>, Error> {
    list_available_with_implementation(
        snapshot,
        implementation,
        metrics,
        command_timeout,
        filter,
        &RealBackend::new(),
    )
    .await
}

async fn list_available_with_implementation(
    snapshot: &EnvironmentSnapshot,
    implementation: ImplementationId,
    metrics: AndroidCliMetrics,
    command_timeout: Duration,
    filter: &PackageFilter,
    backend: &dyn Backend,
) -> Result<Vec<Package>, Error> {
    let tool = package_tool_for_implementation(snapshot, implementation)?;
    let environment = drivers::ToolEnvironment::from(snapshot);
    let invocation = match &tool {
        PackageTool::AndroidCli(android) => drivers::Invocation::android(
            android.clone(),
            &snapshot.paths.sdk_root,
            metrics,
            ["sdk".into(), "list".into(), "--all".into()],
        )
        .with_environment(&environment),
        PackageTool::SdkManager(sdkmanager) => drivers::Invocation::sdkmanager(
            sdkmanager.clone(),
            &snapshot.paths.sdk_root,
            ["--list".into()],
        )
        .with_environment(&environment),
    };
    let cancellation = CancellationToken::new();
    let output = backend
        .execute(invocation, &cancellation, command_timeout)
        .await?;
    let packages = match tool {
        PackageTool::AndroidCli(_) => drivers::android::parse_sdk_list(&output)?,
        PackageTool::SdkManager(_) => drivers::sdkmanager::parse_list(&output)?,
    };
    let host_abi = snapshot.host.android_abi.as_value().map(String::as_str);
    Ok(packages
        .into_iter()
        .filter(|package| filter.matches(&package.id, host_abi))
        .collect())
}

#[cfg(test)]
async fn list_available_with_backend(
    snapshot: &EnvironmentSnapshot,
    policy: &Policy,
    preference: &ToolPreference,
    command_timeout: Duration,
    filter: &PackageFilter,
    backend: &dyn Backend,
) -> Result<Vec<Package>, Error> {
    let implementation = Router::with_config(policy, preference)
        .select(CapabilityId::PackagesListAvailable, snapshot)?;
    list_available_with_implementation(
        snapshot,
        implementation,
        policy.android_cli_metrics,
        command_timeout,
        filter,
        backend,
    )
    .await
}

pub(crate) async fn execute_install(
    package: PackageId,
    snapshot: EnvironmentSnapshot,
    implementation: ImplementationId,
    policy: Policy,
    package_timeout: Duration,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
) -> Result<OperationResult, Error> {
    execute_install_with_impl(
        package,
        snapshot,
        Some(implementation),
        policy,
        package_timeout,
        events,
        cancellation,
        Arc::new(RealBackend::new()),
    )
    .await
}

pub(crate) async fn execute_remove(
    package: PackageId,
    snapshot: EnvironmentSnapshot,
    implementation: ImplementationId,
    policy: Policy,
    package_timeout: Duration,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
) -> Result<OperationResult, Error> {
    execute_remove_with_impl(
        package,
        snapshot,
        Some(implementation),
        policy,
        package_timeout,
        events,
        cancellation,
        Arc::new(RealBackend::new()),
    )
    .await
}

pub(crate) async fn execute_update(
    package: Option<PackageId>,
    snapshot: EnvironmentSnapshot,
    implementation: ImplementationId,
    policy: Policy,
    package_timeout: Duration,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
) -> Result<OperationResult, Error> {
    execute_update_with_impl(
        package,
        snapshot,
        Some(implementation),
        policy,
        package_timeout,
        events,
        cancellation,
        Arc::new(RealBackend::new()),
    )
    .await
}

fn require_explicit_install(policy: &Policy) -> Result<(), Error> {
    if policy.explicit_install {
        Ok(())
    } else {
        Err(Error::new(
            ErrorCode::PreconditionFailed,
            "explicit SDK package management is disabled by policy.explicit_install",
        ))
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn install_missing_package(
    package: &PackageId,
    snapshot: &EnvironmentSnapshot,
    policy: &Policy,
    preference: &ToolPreference,
    package_timeout: Duration,
    events: &mpsc::UnboundedSender<Event>,
    cancellation: &CancellationToken,
    backend: &dyn Backend,
) -> Result<(), Error> {
    package.validate().map_err(Error::from)?;
    let guard = acquire_package_guard(
        snapshot,
        None,
        policy,
        preference,
        CapabilityId::PackagesListAvailable,
        Some(policy.license_acceptance),
        cancellation,
    )
    .await?;
    install_package_with_guard(
        &guard,
        package,
        snapshot,
        policy.android_cli_metrics,
        policy.license_acceptance,
        package_timeout,
        events,
        cancellation,
        backend,
    )
    .await?;
    drop(guard);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn install_package_with_guard(
    guard: &PackageOperationGuard,
    package: &PackageId,
    snapshot: &EnvironmentSnapshot,
    metrics: AndroidCliMetrics,
    license_acceptance: LicenseAcceptance,
    package_timeout: Duration,
    events: &mpsc::UnboundedSender<Event>,
    cancellation: &CancellationToken,
    backend: &dyn Backend,
) -> Result<(), Error> {
    let package_path = package.render_slash();
    let environment = drivers::ToolEnvironment::from(snapshot);
    let invocation = match &guard.tool {
        PackageTool::AndroidCli(android) => drivers::Invocation::android(
            android.clone(),
            &snapshot.paths.sdk_root,
            metrics,
            ["sdk".into(), "install".into(), package_path.clone()],
        )
        .with_environment(&environment),
        PackageTool::SdkManager(sdkmanager) => {
            let inv = drivers::Invocation::sdkmanager(
                sdkmanager.clone(),
                &snapshot.paths.sdk_root,
                ["--install".into(), package.render_semicolon()],
            )
            .with_environment(&environment);
            if license_acceptance == LicenseAcceptance::Allow {
                inv.with_stdin(SDKMANAGER_AUTO_ACCEPT_STDIN)
            } else {
                inv
            }
        }
    };

    let poll_part_files = matches!(guard.tool, PackageTool::AndroidCli(_));
    let output = run_with_progress(
        backend,
        invocation,
        &snapshot.paths.sdk_root,
        poll_part_files,
        package_timeout,
        events,
        cancellation,
    )
    .await?;
    match &guard.tool {
        PackageTool::AndroidCli(_) => drivers::android::require_success(
            &output,
            "Android CLI failed to install the SDK package",
        )?,
        PackageTool::SdkManager(_) => drivers::sdkmanager::require_success(
            &output,
            "sdkmanager failed to install the SDK package",
        )?,
    }

    let installed_on_disk = blocking({
        let dir = snapshot.paths.sdk_root.join(&package_path);
        move || Ok(dir.is_dir())
    })
    .await?;
    if !installed_on_disk {
        return Err(Error::new(
            ErrorCode::Internal,
            format!("SDK package {package_path} was not materialized on disk after install"),
        ));
    }
    let _ = events.send(Event::Progress { ratio: Some(1.0) });
    Ok(())
}

struct PackageOperationGuard {
    tool: PackageTool,
    _process_lock: ProcessWriteLock,
    _directory_locks: DirectoryLocks,
}

async fn acquire_package_guard(
    snapshot: &EnvironmentSnapshot,
    implementation: Option<ImplementationId>,
    policy: &Policy,
    preference: &ToolPreference,
    capability: CapabilityId,
    license_policy: Option<LicenseAcceptance>,
    cancellation: &CancellationToken,
) -> Result<PackageOperationGuard, Error> {
    check_cancelled(cancellation)?;
    let process_lock =
        ProcessWriteLock::acquire(&snapshot.paths.sdk_root, &[PACKAGE_LOCK_KEY.to_owned()])?;
    let tool = match implementation {
        Some(implementation) => package_tool_for_implementation(snapshot, implementation)?,
        None => select_package_tool(snapshot, policy, preference, capability)?,
    };
    if let Some(policy) = license_policy {
        check_license_accepted(&snapshot.paths.sdk_root, policy)?;
    }
    let directory_locks = blocking({
        let root = snapshot.paths.sdk_root.clone();
        move || {
            let locks = DirectoryLocks::acquire(&root, &[PACKAGE_LOCK_KEY.into()])?;
            if license_policy == Some(LicenseAcceptance::Allow) {
                ::environment::ensure_android_sdk_license_accepted(&root)?;
            }
            Ok(locks)
        }
    })
    .await?;
    check_cancelled(cancellation)?;
    Ok(PackageOperationGuard {
        tool,
        _process_lock: process_lock,
        _directory_locks: directory_locks,
    })
}

#[cfg(test)]
async fn execute_install_with_backend(
    package: PackageId,
    snapshot: EnvironmentSnapshot,
    policy: Policy,
    package_timeout: Duration,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
    backend: Arc<dyn Backend>,
) -> Result<OperationResult, Error> {
    execute_install_with_impl(
        package,
        snapshot,
        None,
        policy,
        package_timeout,
        events,
        cancellation,
        backend,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn execute_install_with_impl(
    package: PackageId,
    snapshot: EnvironmentSnapshot,
    implementation: Option<ImplementationId>,
    policy: Policy,
    package_timeout: Duration,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
    backend: Arc<dyn Backend>,
) -> Result<OperationResult, Error> {
    package.validate().map_err(Error::from)?;
    require_explicit_install(&policy)?;
    let guard = acquire_package_guard(
        &snapshot,
        implementation,
        &policy,
        &ToolPreference::default(),
        CapabilityId::PackagesInstall,
        Some(policy.license_acceptance),
        &cancellation,
    )
    .await?;

    let package_path = package.render_slash();
    start_step(
        &events,
        "install",
        format!("install SDK package {package_path}"),
    );

    install_package_with_guard(
        &guard,
        &package,
        &snapshot,
        policy.android_cli_metrics,
        policy.license_acceptance,
        package_timeout,
        &events,
        &cancellation,
        backend.as_ref(),
    )
    .await
    .map_err(|error| failed(error, "install"))?;

    finish_step(&events, "install", "SDK package installed");
    drop(guard);
    Ok(OperationResult::PackageInstalled { package })
}

#[cfg(test)]
async fn execute_remove_with_backend(
    package: PackageId,
    snapshot: EnvironmentSnapshot,
    policy: Policy,
    package_timeout: Duration,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
    backend: Arc<dyn Backend>,
) -> Result<OperationResult, Error> {
    execute_remove_with_impl(
        package,
        snapshot,
        None,
        policy,
        package_timeout,
        events,
        cancellation,
        backend,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn execute_remove_with_impl(
    package: PackageId,
    snapshot: EnvironmentSnapshot,
    implementation: Option<ImplementationId>,
    policy: Policy,
    package_timeout: Duration,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
    backend: Arc<dyn Backend>,
) -> Result<OperationResult, Error> {
    package.validate().map_err(Error::from)?;
    require_explicit_install(&policy)?;
    let guard = acquire_package_guard(
        &snapshot,
        implementation,
        &policy,
        &ToolPreference::default(),
        CapabilityId::PackagesRemove,
        None,
        &cancellation,
    )
    .await?;

    let package_path = package.render_slash();
    start_step(
        &events,
        "remove",
        format!("remove SDK package {package_path}"),
    );

    let environment = drivers::ToolEnvironment::from(&snapshot);
    let invocation = match &guard.tool {
        PackageTool::AndroidCli(android) => drivers::Invocation::android(
            android.clone(),
            &snapshot.paths.sdk_root,
            policy.android_cli_metrics,
            ["sdk".into(), "remove".into(), package_path.clone()],
        )
        .with_environment(&environment),
        PackageTool::SdkManager(sdkmanager) => drivers::Invocation::sdkmanager(
            sdkmanager.clone(),
            &snapshot.paths.sdk_root,
            ["--uninstall".into(), package.render_semicolon()],
        )
        .with_environment(&environment),
    };

    let observer = log_observer(&events, None, None);
    let output = backend
        .execute_streaming(invocation, &cancellation, package_timeout, observer)
        .await
        .map_err(|error| failed(error, "remove"))?;

    match &guard.tool {
        PackageTool::AndroidCli(_) => drivers::android::require_success(
            &output,
            "Android CLI failed to remove the SDK package",
        )
        .map_err(|error| failed(error, "remove"))?,
        PackageTool::SdkManager(_) => drivers::sdkmanager::require_success(
            &output,
            "sdkmanager failed to remove the SDK package",
        )
        .map_err(|error| failed(error, "remove"))?,
    }

    let remains = blocking({
        let sdk_root = snapshot.paths.sdk_root.clone();
        let package = package.clone();
        move || {
            cleanup_empty_package_parents(&sdk_root, &package);
            Ok(sdk_root.join(package.render_slash()).exists())
        }
    })
    .await
    .map_err(|error| failed(error, "remove"))?;
    if remains {
        return Err(failed(
            Error::new(
                ErrorCode::Internal,
                format!("SDK package {package_path} remained on disk after removal"),
            ),
            "remove",
        ));
    }

    finish_step(&events, "remove", "SDK package removed");
    drop(guard);
    Ok(OperationResult::PackageRemoved { package })
}

#[cfg(test)]
async fn execute_update_with_backend(
    package: Option<PackageId>,
    snapshot: EnvironmentSnapshot,
    policy: Policy,
    package_timeout: Duration,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
    backend: Arc<dyn Backend>,
) -> Result<OperationResult, Error> {
    execute_update_with_impl(
        package,
        snapshot,
        None,
        policy,
        package_timeout,
        events,
        cancellation,
        backend,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn execute_update_with_impl(
    package: Option<PackageId>,
    snapshot: EnvironmentSnapshot,
    implementation: Option<ImplementationId>,
    policy: Policy,
    package_timeout: Duration,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
    backend: Arc<dyn Backend>,
) -> Result<OperationResult, Error> {
    if let Some(package) = &package {
        package.validate().map_err(Error::from)?;
        let installed = snapshot
            .installed_packages
            .iter()
            .any(|entry| entry.installed && &entry.id == package)
            || ::environment::discovery::has_installed_package_on_disk(
                &snapshot.paths.sdk_root,
                package,
            );
        if !installed {
            return Err(Error::new(
                ErrorCode::PackageNotFound,
                format!(
                    "SDK package {} is not installed",
                    package.render_semicolon()
                ),
            ));
        }
    }
    require_explicit_install(&policy)?;
    let guard = acquire_package_guard(
        &snapshot,
        implementation,
        &policy,
        &ToolPreference::default(),
        CapabilityId::PackagesUpdate,
        Some(policy.license_acceptance),
        &cancellation,
    )
    .await?;

    let description = match &package {
        Some(id) => format!("update SDK package {}", id.render_slash()),
        None => "update installed SDK packages".into(),
    };
    start_step(&events, "update", description);

    let environment = drivers::ToolEnvironment::from(&snapshot);
    let invocation = match &guard.tool {
        PackageTool::AndroidCli(android) => {
            let mut args = vec!["sdk".to_owned(), "update".to_owned()];
            if let Some(id) = &package {
                args.push(id.render_slash());
            }
            drivers::Invocation::android(
                android.clone(),
                &snapshot.paths.sdk_root,
                policy.android_cli_metrics,
                args,
            )
            .with_environment(&environment)
        }
        PackageTool::SdkManager(sdkmanager) => {
            let args = match &package {
                Some(id) => vec!["--install".to_owned(), id.render_semicolon()],
                None => vec!["--update".to_owned()],
            };
            let inv =
                drivers::Invocation::sdkmanager(sdkmanager.clone(), &snapshot.paths.sdk_root, args)
                    .with_environment(&environment);
            if policy.license_acceptance == LicenseAcceptance::Allow {
                inv.with_stdin(SDKMANAGER_AUTO_ACCEPT_STDIN)
            } else {
                inv
            }
        }
    };

    let poll_part_files = matches!(guard.tool, PackageTool::AndroidCli(_));
    let output = run_with_progress(
        backend.as_ref(),
        invocation,
        &snapshot.paths.sdk_root,
        poll_part_files,
        package_timeout,
        &events,
        &cancellation,
    )
    .await
    .map_err(|error| failed(error, "update"))?;

    match &guard.tool {
        PackageTool::AndroidCli(_) => {
            drivers::android::require_success(&output, "Android CLI failed to update SDK packages")
                .map_err(|error| failed(error, "update"))?
        }
        PackageTool::SdkManager(_) => drivers::sdkmanager::require_success(
            &output,
            "sdkmanager failed to update SDK packages",
        )
        .map_err(|error| failed(error, "update"))?,
    }

    let _ = events.send(Event::Progress { ratio: Some(1.0) });
    finish_step(&events, "update", "SDK packages updated");
    drop(guard);
    Ok(OperationResult::PackagesUpdated { package })
}

pub(crate) fn check_license_accepted(
    sdk_root: &Path,
    policy: LicenseAcceptance,
) -> Result<(), Error> {
    match policy {
        LicenseAcceptance::Never => {
            if ::environment::android_sdk_license_accepted(sdk_root) {
                Ok(())
            } else {
                let message = format!(
                    "Android SDK license {} has not been accepted",
                    ::environment::ANDROID_SDK_LICENSE_ID
                );
                let reason = Reason::with_remedies(
                    ReasonCode::ToolNotReady,
                    message.clone(),
                    vec![::environment::android_sdk_license_remedy(sdk_root)],
                );
                Err(Error::new(ErrorCode::PreconditionFailed, message).with_reasons(vec![reason]))
            }
        }
        LicenseAcceptance::Allow => Ok(()),
    }
}

async fn run_with_progress(
    backend: &dyn Backend,
    invocation: drivers::Invocation,
    sdk_root: &Path,
    poll_part_files: bool,
    package_timeout: Duration,
    events: &mpsc::UnboundedSender<Event>,
    cancellation: &CancellationToken,
) -> Result<process::Output, Error> {
    let last_ratio = Arc::new(Mutex::new(None::<Option<f64>>));
    let monitor_stop = CancellationToken::new();
    let monitor_handle = poll_part_files.then(|| {
        let sdk_root = sdk_root.to_path_buf();
        let events = events.clone();
        let last_ratio = Arc::clone(&last_ratio);
        let monitor_stop = monitor_stop.clone();
        tokio::spawn(async move {
            loop {
                if let Some(progress) = probe_part_progress(&sdk_root) {
                    emit_progress_if_changed(&events, &last_ratio, progress);
                }
                tokio::select! {
                    _ = monitor_stop.cancelled() => break,
                    _ = sleep(PROGRESS_POLL_INTERVAL) => {}
                }
            }
        })
    });

    let observer = log_observer(
        events,
        poll_part_files.then(|| sdk_root.to_path_buf()),
        Some(Arc::clone(&last_ratio)),
    );
    let result = backend
        .execute_streaming(invocation, cancellation, package_timeout, observer)
        .await;
    monitor_stop.cancel();
    if let Some(handle) = monitor_handle {
        let _ = handle.await;
    }

    if let Err(ref error) = result {
        if poll_part_files && matches!(error.code, ErrorCode::Cancelled | ErrorCode::Timeout) {
            cleanup_part_files(sdk_root);
        }
    }
    result
}

fn log_observer(
    events: &mpsc::UnboundedSender<Event>,
    sdk_root: Option<PathBuf>,
    last_ratio: Option<Arc<Mutex<Option<Option<f64>>>>>,
) -> process::StreamObserver {
    let events = events.clone();
    Arc::new(move |stream, line| {
        let _ = events.send(Event::Log {
            stream,
            line: line.into(),
        });
        if let Some(last_ratio) = &last_ratio {
            if let Some(progress) = drivers::sdkmanager::parse_transfer_progress_ratio(line) {
                emit_progress_if_changed(&events, last_ratio, progress);
            } else if let Some(sdk_root) = &sdk_root {
                if let Some(progress) = probe_part_progress(sdk_root) {
                    emit_progress_if_changed(&events, last_ratio, progress);
                } else if line.contains("https://") || line.contains("http://") {
                    emit_progress_if_changed(&events, last_ratio, None);
                }
            }
        }
    })
}

fn emit_progress_if_changed(
    events: &mpsc::UnboundedSender<Event>,
    last_ratio: &Arc<Mutex<Option<Option<f64>>>>,
    next: Option<f64>,
) {
    let mut guard = last_ratio.lock().unwrap();
    let changed = match (*guard, next) {
        (None, _) => true,
        (Some(None), Some(_)) => true,
        (Some(Some(prev)), Some(curr)) => curr > prev && (curr - prev) >= 0.005,
        _ => false,
    };
    if changed {
        *guard = Some(next);
        let _ = events.send(Event::Progress { ratio: next });
    }
}

/// Probes `<sdk>/.sdk/arch/*.part` and matches archive SHAs against `<sdk>/.sdk/objects/*`
/// to compute download progress.
pub(crate) fn probe_part_progress(sdk_root: &Path) -> Option<Option<f64>> {
    let arch_dir = sdk_root.join(".sdk/arch");
    let entries = fs::read_dir(&arch_dir).ok()?;
    let mut part_files = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if let Some(sha) = name.strip_suffix(".part") {
            if let Ok(metadata) = entry.metadata() {
                part_files.push((sha.to_ascii_lowercase(), metadata.len()));
            }
        }
    }
    if part_files.is_empty() {
        return None;
    }

    let expected_sizes = read_archive_expected_sizes(&sdk_root.join(".sdk/objects"));
    let mut current_total = 0_u64;
    let mut expected_total = 0_u64;
    for (sha, current_len) in &part_files {
        if let Some(&expected) = expected_sizes.get(sha) {
            if expected > 0 {
                current_total = current_total.saturating_add(*current_len);
                expected_total = expected_total.saturating_add(expected);
            }
        }
    }

    if expected_total > 0 {
        let ratio = (current_total as f64 / expected_total as f64).clamp(0.0, 1.0);
        Some(Some(ratio))
    } else {
        Some(None)
    }
}

/// Scans materialized SDK index protobuf objects under `<sdk>/.sdk/objects` for
/// `(field 4: varint size, field 5: 40-byte hex archive SHA-1)` pairs.
fn read_archive_expected_sizes(objects_dir: &Path) -> BTreeMap<String, u64> {
    let mut sizes = BTreeMap::new();
    let Ok(entries) = fs::read_dir(objects_dir) else {
        return sizes;
    };
    for entry in entries.filter_map(Result::ok) {
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() || metadata.len() > 64 * 1024 {
            continue;
        }
        let Ok(bytes) = fs::read(entry.path()) else {
            continue;
        };
        extract_sha_sizes_from_proto(&bytes, &mut sizes);
    }
    sizes
}

fn extract_sha_sizes_from_proto(bytes: &[u8], sizes: &mut BTreeMap<String, u64>) {
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == 0x20 {
            if let Some((size, next)) = read_varint(&bytes[index + 1..]) {
                let sha_tag_index = index + 1 + next;
                if sha_tag_index + 2 + 40 <= bytes.len()
                    && bytes[sha_tag_index] == 0x2a
                    && bytes[sha_tag_index + 1] == 40
                {
                    let sha_bytes = &bytes[sha_tag_index + 2..sha_tag_index + 42];
                    if sha_bytes.iter().all(u8::is_ascii_hexdigit) {
                        if let Ok(sha) = std::str::from_utf8(sha_bytes) {
                            sizes.insert(sha.to_ascii_lowercase(), size);
                            index = sha_tag_index + 42;
                            continue;
                        }
                    }
                }
            }
        }
        index += 1;
    }
}

fn read_varint(bytes: &[u8]) -> Option<(u64, usize)> {
    let mut value = 0_u64;
    let mut shift = 0_u32;
    for (index, &byte) in bytes.iter().take(10).enumerate() {
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some((value, index + 1));
        }
        shift += 7;
    }
    None
}

fn cleanup_part_files(sdk_root: &Path) {
    let arch_dir = sdk_root.join(".sdk/arch");
    let Ok(entries) = fs::read_dir(arch_dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(".part"))
        {
            let _ = fs::remove_file(path);
        }
    }
}

/// Removes empty directories left behind by `android sdk remove` along the package path,
/// stopping before `sdk_root`.
pub(crate) fn cleanup_empty_package_parents(sdk_root: &Path, package: &PackageId) {
    let package_dir = sdk_root.join(package.render_slash());
    let mut current = Some(package_dir.as_path());
    while let Some(dir) = current {
        if dir == sdk_root || !dir.starts_with(sdk_root) {
            break;
        }
        if dir.exists() && fs::remove_dir(dir).is_err() {
            break;
        }
        current = dir.parent();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{BoxFuture, ChildProcess};
    use model::{
        CpuArchitecture, Field, Host, LogStream, PackageKind, Platform, PlatformPaths, ToolNames,
        ToolSource, ToolState, ToolStatus, ValueSource,
    };
    use process::CommandSpec;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ROOT: AtomicU64 = AtomicU64::new(1);

    fn temp_root(suffix: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "{}pkg_{}_{}_{suffix}",
            model::test_avd_prefix(),
            std::process::id(),
            NEXT_ROOT.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn snapshot(root: &Path) -> EnvironmentSnapshot {
        let sdk_root = root.join("sdk");
        fs::create_dir_all(&sdk_root).unwrap();
        EnvironmentSnapshot {
            host: Host {
                platform: Platform::MacOs,
                architecture: CpuArchitecture::Arm64,
                android_abi: Field::present("arm64-v8a".into()),
                supported: true,
            },
            paths: PlatformPaths {
                sdk_root,
                user_root: root.join("user"),
                avd_root: root.join("user/avd"),
                runtime_root: root.join("runtime"),
                data_root: root.join("data"),
            },
            sdk_root_source: ValueSource::CallerOverride,
            environment: Vec::new(),
            tool_names: ToolNames {
                android: "android".into(),
                adb: "adb".into(),
                emulator: "emulator".into(),
                sdkmanager: "sdkmanager".into(),
                avdmanager: "avdmanager".into(),
            },
            tools: vec![ToolStatus {
                name: "android".into(),
                path: Some(PathBuf::from("/bin/android")),
                version: Field::Unavailable,
                state: ToolState::Available,
                source: Some(ToolSource::SearchPath),
                package: None,
                reasons: Vec::new(),
                diagnostic: None,
            }],
            legacy_tools: Vec::new(),
            installed_packages: Vec::new(),
            incomplete_plans: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    fn accept_license(sdk_root: &Path) {
        let licenses = sdk_root.join("licenses");
        fs::create_dir_all(&licenses).unwrap();
        fs::write(
            licenses.join(::environment::ANDROID_SDK_LICENSE_ID),
            format!("{}\n", ::environment::ANDROID_SDK_LICENSE_HASH),
        )
        .unwrap();
    }

    struct FakePackageBackend;

    impl Backend for FakePackageBackend {
        fn spawn_detached(
            &self,
            _spec: CommandSpec,
            _stdout_path: &Path,
            _stderr_path: &Path,
            _cancellation: &CancellationToken,
        ) -> Result<Box<dyn ChildProcess>, Error> {
            unreachable!()
        }

        fn process_executable(&self, _pid: u32) -> Result<Option<PathBuf>, Error> {
            Ok(None)
        }

        fn signal(&self, _pid: u32, _signal: platform::ProcessSignal) -> Result<(), Error> {
            unreachable!()
        }

        fn execute<'a>(
            &'a self,
            invocation: drivers::Invocation,
            _cancellation: &'a CancellationToken,
            _timeout: Duration,
        ) -> BoxFuture<'a, Result<process::Output, Error>> {
            Box::pin(async move {
                if invocation.tool == drivers::Tool::SdkManager
                    && invocation.args.iter().any(|arg| arg == "--list")
                {
                    let fixture: serde_json::Value = serde_json::from_str(include_str!(
                        "../../../fixtures/linux-arm64/sdkmanager/20.0/list.json"
                    ))
                    .unwrap();
                    return Ok(process::Output {
                        status: Some(0),
                        stdout: fixture["stdout"].as_str().unwrap().to_owned(),
                        stderr: fixture["stderr"].as_str().unwrap().to_owned(),
                    });
                }
                if invocation.args.iter().any(|arg| arg == "list") {
                    let fixture: serde_json::Value = serde_json::from_str(include_str!(
                        "../../../fixtures/macos-arm64/android/1.0.15985488/sdk-list-all.json"
                    ))
                    .unwrap();
                    return Ok(process::Output {
                        status: Some(0),
                        stdout: fixture["stdout"].as_str().unwrap().to_owned(),
                        stderr: String::new(),
                    });
                }
                Ok(process::Output {
                    status: Some(0),
                    stdout: String::new(),
                    stderr: String::new(),
                })
            })
        }

        fn execute_streaming<'a>(
            &'a self,
            invocation: drivers::Invocation,
            _cancellation: &'a CancellationToken,
            _timeout: Duration,
            observer: process::StreamObserver,
        ) -> BoxFuture<'a, Result<process::Output, Error>> {
            Box::pin(async move {
                let sdk_root = PathBuf::from(&invocation.environment["ANDROID_SDK_ROOT"]);
                if invocation.tool == drivers::Tool::SdkManager {
                    if invocation.args.iter().any(|arg| arg == "--install") {
                        let pkg = PackageId::parse(invocation.args.last().unwrap()).unwrap();
                        observer(
                            LogStream::Stdout,
                            "[====================                   ] 50% Downloading...",
                        );
                        fs::create_dir_all(sdk_root.join(pkg.render_slash())).unwrap();
                        return Ok(process::Output {
                            status: Some(0),
                            stdout: "[=======================================] 100% Done\n".into(),
                            stderr: String::new(),
                        });
                    }
                    if invocation.args.iter().any(|arg| arg == "--uninstall") {
                        let pkg = PackageId::parse(invocation.args.last().unwrap()).unwrap();
                        let pkg_dir = sdk_root.join(pkg.render_slash());
                        let _ = fs::remove_file(pkg_dir.join("source.properties"));
                        let _ = fs::remove_dir(&pkg_dir);
                        return Ok(process::Output {
                            status: Some(0),
                            stdout: "done\n".into(),
                            stderr: String::new(),
                        });
                    }
                    if invocation.args.iter().any(|arg| arg == "--update") {
                        observer(
                            LogStream::Stdout,
                            "[=======================================] 100% Computing updates...",
                        );
                        return Ok(process::Output {
                            status: Some(0),
                            stdout: "done\n".into(),
                            stderr: String::new(),
                        });
                    }
                }
                if invocation.args.iter().any(|arg| arg == "install") {
                    let pkg = invocation.args.last().unwrap();
                    let sha = "5b91ef80a5eb60d7b7167528db259c2a12d20e9c";
                    let objects_dir = sdk_root.join(".sdk/objects");
                    let arch_dir = sdk_root.join(".sdk/arch");
                    fs::create_dir_all(&objects_dir).unwrap();
                    fs::create_dir_all(&arch_dir).unwrap();

                    // Write a materialized SDK entry with size = 1000 bytes (varint 0xe8 0x07) and 40-char sha
                    let mut proto = vec![0x20, 0xe8, 0x07, 0x2a, 40];
                    proto.extend_from_slice(sha.as_bytes());
                    fs::write(objects_dir.join("materialized"), proto).unwrap();

                    let part_path = arch_dir.join(format!("{sha}.part"));
                    fs::write(&part_path, vec![0_u8; 500]).unwrap();
                    observer(
                        LogStream::Stdout,
                        "https://dl.google.com/android/repository/sys-img.zip...",
                    );
                    let _ = fs::remove_file(&part_path);
                    fs::create_dir_all(sdk_root.join(pkg)).unwrap();
                    return Ok(process::Output {
                        status: Some(0),
                        stdout: "https://dl.google.com/android/repository/sys-img.zip...\n".into(),
                        stderr: String::new(),
                    });
                }
                if invocation.args.iter().any(|arg| arg == "remove") {
                    let pkg = invocation.args.last().unwrap();
                    let pkg_dir = sdk_root.join(pkg);
                    let _ = fs::remove_file(pkg_dir.join("source.properties"));
                    let _ = fs::remove_dir(&pkg_dir);
                    observer(LogStream::Stdout, &format!("Removed {pkg}"));
                    return Ok(process::Output {
                        status: Some(0),
                        stdout: format!("Removed {pkg}\n"),
                        stderr: String::new(),
                    });
                }
                if invocation.args.iter().any(|arg| arg == "update") {
                    observer(LogStream::Stdout, "Updated packages");
                    return Ok(process::Output {
                        status: Some(0),
                        stdout: "Updated packages\n".into(),
                        stderr: String::new(),
                    });
                }
                unreachable!()
            })
        }
    }

    #[tokio::test]
    async fn list_available_filters_by_host_abi_api_and_tag() {
        let root = temp_root("list");
        let snapshot = snapshot(&root);
        let backend = FakePackageBackend;

        let default_packages = list_available_with_backend(
            &snapshot,
            &Policy::default(),
            &ToolPreference::default(),
            crate::backend::COMMAND_TIMEOUT,
            &PackageFilter::default(),
            &backend,
        )
        .await
        .unwrap();
        assert!(default_packages
            .iter()
            .filter(|pkg| pkg.id.kind == PackageKind::SystemImage)
            .all(|pkg| pkg.id.abi.as_deref() == Some("arm64-v8a")));

        let filtered = list_available_with_backend(
            &snapshot,
            &Policy::default(),
            &ToolPreference::default(),
            crate::backend::COMMAND_TIMEOUT,
            &PackageFilter {
                kind: Some(PackageKind::SystemImage),
                api: Some("35".into()),
                tag: Some("google_apis".into()),
                abi: Some("x86_64".into()),
                all_abis: false,
            },
            &backend,
        )
        .await
        .unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(
            filtered[0].id.render_slash(),
            "system-images/android-35/google_apis/x86_64"
        );

        let mut sdkmanager_snapshot = snapshot.clone();
        sdkmanager_snapshot.tools = vec![ToolStatus {
            name: "sdkmanager".into(),
            path: Some(PathBuf::from("/sdk/cmdline-tools/20.0/bin/sdkmanager")),
            version: Field::Unavailable,
            state: ToolState::Available,
            source: Some(ToolSource::SdkPackage),
            package: None,
            reasons: Vec::new(),
            diagnostic: None,
        }];
        let via_sdkmanager = list_available_with_backend(
            &sdkmanager_snapshot,
            &Policy::default(),
            &ToolPreference::default(),
            crate::backend::COMMAND_TIMEOUT,
            &PackageFilter::default(),
            &backend,
        )
        .await
        .unwrap();
        assert!(!via_sdkmanager.is_empty());

        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn install_rejects_unaccepted_license_and_reports_progress_when_accepted() {
        let root = temp_root("install");
        let snapshot = snapshot(&root);
        let package = PackageId::parse("system-images/android-35/google_apis/arm64-v8a").unwrap();
        let (events, mut rx) = mpsc::unbounded_channel();

        let err = execute_install_with_backend(
            package.clone(),
            snapshot.clone(),
            Policy::default(),
            crate::backend::PACKAGE_TIMEOUT,
            events,
            CancellationToken::new(),
            Arc::new(FakePackageBackend),
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::PreconditionFailed);
        assert_eq!(err.reasons.len(), 1);
        assert_eq!(err.reasons[0].code, ReasonCode::ToolNotReady);
        assert_eq!(err.reasons[0].remedies.len(), 1);
        assert_eq!(err.reasons[0].remedies[0].kind, model::RemedyKind::Manual);
        assert!(rx.try_recv().is_err());

        // LicenseAcceptance::Allow writes the license hash and succeeds without prior acceptance
        let allow_policy = Policy {
            license_acceptance: LicenseAcceptance::Allow,
            ..Policy::default()
        };
        let (events, mut rx) = mpsc::unbounded_channel();
        let result = execute_install_with_backend(
            package.clone(),
            snapshot.clone(),
            allow_policy,
            crate::backend::PACKAGE_TIMEOUT,
            events,
            CancellationToken::new(),
            Arc::new(FakePackageBackend),
        )
        .await
        .unwrap();
        assert_eq!(
            result,
            OperationResult::PackageInstalled {
                package: package.clone()
            }
        );
        assert!(::environment::android_sdk_license_accepted(
            &snapshot.paths.sdk_root
        ));

        // explicit_install = false rejects explicit install, update, and remove
        let disabled_policy = Policy {
            explicit_install: false,
            ..Policy::default()
        };
        let disabled_err = execute_install_with_backend(
            package.clone(),
            snapshot.clone(),
            disabled_policy.clone(),
            crate::backend::PACKAGE_TIMEOUT,
            mpsc::unbounded_channel().0,
            CancellationToken::new(),
            Arc::new(FakePackageBackend),
        )
        .await
        .unwrap_err();
        assert_eq!(disabled_err.code, ErrorCode::PreconditionFailed);
        let disabled_remove_err = execute_remove_with_backend(
            package,
            snapshot.clone(),
            disabled_policy,
            crate::backend::PACKAGE_TIMEOUT,
            mpsc::unbounded_channel().0,
            CancellationToken::new(),
            Arc::new(FakePackageBackend),
        )
        .await
        .unwrap_err();
        assert_eq!(disabled_remove_err.code, ErrorCode::PreconditionFailed);

        let collected = std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
        assert!(collected.iter().any(|event| matches!(
            event,
            Event::Progress { ratio: Some(r) } if (*r - 0.5).abs() < 0.01
        )));
        assert!(collected.iter().any(|event| matches!(
            event,
            Event::Progress { ratio: Some(r) } if (*r - 1.0).abs() < f64::EPSILON
        )));
        assert!(collected
            .iter()
            .any(|event| matches!(event, Event::Log { .. })));

        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn remove_cleans_up_empty_parent_directories_under_sdk_root() {
        let root = temp_root("remove");
        let snapshot = snapshot(&root);
        let package = PackageId::parse("system-images/android-35/google_apis/arm64-v8a").unwrap();
        let pkg_dir = snapshot.paths.sdk_root.join(package.render_slash());
        fs::create_dir_all(&pkg_dir).unwrap();
        fs::write(pkg_dir.join("source.properties"), "Pkg.Revision=9.0.0\n").unwrap();
        // Keep another sibling under system-images/android-36 so system-images itself stays
        fs::create_dir_all(snapshot.paths.sdk_root.join("system-images/android-36")).unwrap();

        let (events, _rx) = mpsc::unbounded_channel();
        let result = execute_remove_with_backend(
            package.clone(),
            snapshot.clone(),
            Policy::default(),
            crate::backend::PACKAGE_TIMEOUT,
            events,
            CancellationToken::new(),
            Arc::new(FakePackageBackend),
        )
        .await
        .unwrap();
        assert_eq!(result, OperationResult::PackageRemoved { package });
        assert!(!snapshot
            .paths
            .sdk_root
            .join("system-images/android-35")
            .exists());
        assert!(snapshot.paths.sdk_root.join("system-images").exists());

        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn update_checks_license_and_returns_packages_updated() {
        let root = temp_root("update");
        let snapshot = snapshot(&root);
        accept_license(&snapshot.paths.sdk_root);

        let (events, _rx) = mpsc::unbounded_channel();
        let result = execute_update_with_backend(
            None,
            snapshot.clone(),
            Policy::default(),
            crate::backend::PACKAGE_TIMEOUT,
            events,
            CancellationToken::new(),
            Arc::new(FakePackageBackend),
        )
        .await
        .unwrap();
        assert_eq!(result, OperationResult::PackagesUpdated { package: None });

        let uninstalled = PackageId::parse("platforms;android-35").unwrap();
        let missing_err = execute_update_with_backend(
            Some(uninstalled),
            snapshot.clone(),
            Policy::default(),
            crate::backend::PACKAGE_TIMEOUT,
            mpsc::unbounded_channel().0,
            CancellationToken::new(),
            Arc::new(FakePackageBackend),
        )
        .await
        .unwrap_err();
        assert_eq!(missing_err.code, ErrorCode::PackageNotFound);

        fs::remove_dir_all(root).unwrap();
    }
}
