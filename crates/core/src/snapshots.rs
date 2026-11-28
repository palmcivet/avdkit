use std::{sync::Arc, time::Duration};

use model::{
    AvdId, EnvironmentSnapshot, Error, ErrorCode, Event, OperationResult, Serial, Snapshot,
    SnapshotId,
};
use process::CancellationToken;
use tokio::sync::mpsc;

use crate::{
    backend::{blocking, tool_path, Backend, RealBackend},
    executor::{DirectoryLocks, ProcessWriteLock},
    operation::{check_cancelled, emit_output, failed_step as failed, finish_step, start_step},
    runtime::{self, RunningTarget},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum SnapshotVerb {
    Save,
    Load,
    Delete,
}

impl SnapshotVerb {
    fn subcommand(self) -> &'static str {
        match self {
            Self::Save => "save",
            Self::Load => "load",
            Self::Delete => "del",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Save => "save",
            Self::Load => "load",
            Self::Delete => "delete",
        }
    }

    fn action_phrase(self) -> &'static str {
        match self {
            Self::Save => "save snapshot",
            Self::Load => "load snapshot",
            Self::Delete => "delete snapshot",
        }
    }

    fn step_id(self) -> &'static str {
        match self {
            Self::Save => "save_snapshot",
            Self::Load => "load_snapshot",
            Self::Delete => "delete_snapshot",
        }
    }

    fn past_participle(self) -> &'static str {
        match self {
            Self::Save => "saved",
            Self::Load => "loaded",
            Self::Delete => "deleted",
        }
    }
}

struct SnapshotLocks {
    _process_lock: ProcessWriteLock,
    _directory_locks: DirectoryLocks,
}

pub(crate) async fn list(
    snapshot: &EnvironmentSnapshot,
    id: &AvdId,
) -> Result<Vec<Snapshot>, Error> {
    let avd_root = snapshot.paths.avd_root.clone();
    let user_root = snapshot.paths.user_root.clone();
    let id = id.clone();
    blocking(move || avdfs::AvdStore::new(avd_root, user_root).list_snapshots(&id)).await
}

#[derive(Clone, Copy)]
pub(crate) struct SnapshotTimeouts {
    pub(crate) snapshot: Duration,
    pub(crate) adb_query: Duration,
}

impl Default for SnapshotTimeouts {
    fn default() -> Self {
        Self {
            snapshot: crate::backend::SNAPSHOT_TIMEOUT,
            adb_query: runtime::ADB_QUERY_TIMEOUT,
        }
    }
}

pub(crate) async fn execute_save(
    id: AvdId,
    snapshot_id: SnapshotId,
    snapshot: EnvironmentSnapshot,
    timeouts: SnapshotTimeouts,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
) -> Result<OperationResult, Error> {
    execute_online_with_backend(
        SnapshotVerb::Save,
        id,
        snapshot_id,
        snapshot,
        timeouts,
        events,
        cancellation,
        Arc::new(RealBackend::new()),
    )
    .await
}

pub(crate) async fn execute_load(
    id: AvdId,
    snapshot_id: SnapshotId,
    snapshot: EnvironmentSnapshot,
    timeouts: SnapshotTimeouts,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
) -> Result<OperationResult, Error> {
    execute_online_with_backend(
        SnapshotVerb::Load,
        id,
        snapshot_id,
        snapshot,
        timeouts,
        events,
        cancellation,
        Arc::new(RealBackend::new()),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn execute_delete(
    id: AvdId,
    snapshot_id: SnapshotId,
    snapshot: EnvironmentSnapshot,
    use_adb: bool,
    allow_file_operations: bool,
    timeouts: SnapshotTimeouts,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
) -> Result<OperationResult, Error> {
    execute_delete_with_backend(
        id,
        snapshot_id,
        snapshot,
        DeletePolicy {
            use_adb,
            allow_file_operations,
            timeouts,
        },
        events,
        cancellation,
        Arc::new(RealBackend::new()),
    )
    .await
}

#[derive(Clone, Copy)]
struct DeletePolicy {
    use_adb: bool,
    allow_file_operations: bool,
    timeouts: SnapshotTimeouts,
}

#[allow(clippy::too_many_arguments)]
async fn execute_online_with_backend(
    verb: SnapshotVerb,
    id: AvdId,
    snapshot_id: SnapshotId,
    snapshot: EnvironmentSnapshot,
    timeouts: SnapshotTimeouts,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
    backend: Arc<dyn Backend>,
) -> Result<OperationResult, Error> {
    let locks = acquire_snapshot_locks(&snapshot, &id, &cancellation).await?;
    let serial = require_single_connected_instance(
        backend.as_ref(),
        &snapshot,
        &id,
        verb,
        timeouts.adb_query,
        &cancellation,
    )
    .await?;
    if verb == SnapshotVerb::Save
        && !runtime::is_instance_ready(
            backend.as_ref(),
            &snapshot,
            &serial,
            timeouts.adb_query,
            &cancellation,
        )
        .await?
    {
        return Err(Error::new(
            ErrorCode::PreconditionFailed,
            format!("Android virtual device {id} has not finished booting"),
        ));
    }

    let step = verb.step_id();
    start_step(
        &events,
        step,
        format!("{} {snapshot_id} for {id}", verb.action_phrase()),
    );
    if let Err(error) = run_adb_snapshot(
        backend.as_ref(),
        &snapshot,
        &serial,
        verb,
        &snapshot_id,
        timeouts.snapshot,
        &events,
        &cancellation,
    )
    .await
    {
        if verb == SnapshotVerb::Save {
            let avd_root = snapshot.paths.avd_root.clone();
            let user_root = snapshot.paths.user_root.clone();
            let id = id.clone();
            let snapshot_id = snapshot_id.clone();
            let _ = blocking(move || {
                avdfs::AvdStore::new(avd_root, user_root)
                    .remove_empty_snapshot_dir(&id, &snapshot_id)
            })
            .await;
        }
        return Err(failed(error, step));
    }
    finish_step(
        &events,
        step,
        format!("snapshot {snapshot_id} {}", verb.past_participle()),
    );
    drop(locks);

    Ok(match verb {
        SnapshotVerb::Save => OperationResult::SnapshotSaved {
            id,
            snapshot: snapshot_id,
        },
        SnapshotVerb::Load => OperationResult::SnapshotLoaded {
            id,
            snapshot: snapshot_id,
        },
        SnapshotVerb::Delete => unreachable!(),
    })
}

async fn execute_delete_with_backend(
    id: AvdId,
    snapshot_id: SnapshotId,
    snapshot: EnvironmentSnapshot,
    policy: DeletePolicy,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
    backend: Arc<dyn Backend>,
) -> Result<OperationResult, Error> {
    let locks = acquire_snapshot_locks(&snapshot, &id, &cancellation).await?;
    let step = SnapshotVerb::Delete.step_id();

    if policy.use_adb {
        match runtime::resolve_running_target(
            backend.as_ref(),
            &snapshot,
            &id,
            policy.timeouts.adb_query,
            &cancellation,
        )
        .await?
        {
            RunningTarget::Multiple => {
                return Err(Error::new(
                    ErrorCode::PreconditionFailed,
                    format!("cannot delete snapshot while multiple instances of {id} are running"),
                ));
            }
            RunningTarget::SingleNotConnected => {
                return Err(Error::new(
                    ErrorCode::PreconditionFailed,
                    format!("Android virtual device {id} is not ready in adb"),
                ));
            }
            RunningTarget::SingleConnected(serial) => {
                start_step(
                    &events,
                    step,
                    format!("delete snapshot {snapshot_id} for {id}"),
                );
                run_adb_snapshot(
                    backend.as_ref(),
                    &snapshot,
                    &serial,
                    SnapshotVerb::Delete,
                    &snapshot_id,
                    policy.timeouts.snapshot,
                    &events,
                    &cancellation,
                )
                .await
                .map_err(|error| failed(error, step))?;
                blocking({
                    let avd_root = snapshot.paths.avd_root.clone();
                    let user_root = snapshot.paths.user_root.clone();
                    let id = id.clone();
                    let snapshot_id = snapshot_id.clone();
                    move || {
                        avdfs::AvdStore::new(avd_root, user_root)
                            .remove_empty_snapshot_dir(&id, &snapshot_id)
                    }
                })
                .await
                .map_err(|error| failed(error, step))?;
                finish_step(&events, step, format!("snapshot {snapshot_id} deleted"));
                drop(locks);
                return Ok(OperationResult::SnapshotDeleted {
                    id,
                    snapshot: snapshot_id,
                });
            }
            RunningTarget::Stopped => {}
        }
    } else if runtime::has_live_discovery_record(backend.as_ref(), &snapshot, &id).await? {
        return Err(Error::new(
            ErrorCode::DeviceRunning,
            format!(
                "cannot delete snapshot without adb while Android virtual device {id} is running"
            ),
        ));
    }

    if !policy.allow_file_operations {
        return Err(Error::new(
            ErrorCode::PreconditionFailed,
            "offline snapshot deletion requires policy.file_operations",
        ));
    }
    check_cancelled(&cancellation)?;
    start_step(
        &events,
        step,
        format!("delete snapshot {snapshot_id} for {id}"),
    );
    blocking({
        let avd_root = snapshot.paths.avd_root.clone();
        let user_root = snapshot.paths.user_root.clone();
        let id = id.clone();
        let snapshot_id = snapshot_id.clone();
        move || avdfs::AvdStore::new(avd_root, user_root).delete_snapshot(&id, &snapshot_id)
    })
    .await
    .map_err(|error| failed(error, step))?;
    finish_step(&events, step, format!("snapshot {snapshot_id} deleted"));
    drop(locks);
    Ok(OperationResult::SnapshotDeleted {
        id,
        snapshot: snapshot_id,
    })
}

async fn acquire_snapshot_locks(
    snapshot: &EnvironmentSnapshot,
    id: &AvdId,
    cancellation: &CancellationToken,
) -> Result<SnapshotLocks, Error> {
    let keys = vec![id.to_string()];
    let process_lock = ProcessWriteLock::acquire(&snapshot.paths.avd_root, &keys)?;
    check_cancelled(cancellation)?;
    let avd_root = snapshot.paths.avd_root.clone();
    let user_root = snapshot.paths.user_root.clone();
    let id = id.clone();
    let directory_locks = blocking(move || {
        avdfs::AvdStore::new(&avd_root, user_root).get(&id)?;
        DirectoryLocks::acquire(&avd_root, &keys)
    })
    .await?;
    check_cancelled(cancellation)?;
    Ok(SnapshotLocks {
        _process_lock: process_lock,
        _directory_locks: directory_locks,
    })
}

async fn require_single_connected_instance(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    id: &AvdId,
    verb: SnapshotVerb,
    adb_query: Duration,
    cancellation: &CancellationToken,
) -> Result<Serial, Error> {
    match runtime::resolve_running_target(backend, snapshot, id, adb_query, cancellation).await? {
        RunningTarget::SingleConnected(serial) => Ok(serial),
        RunningTarget::Stopped => Err(Error::new(
            ErrorCode::PreconditionFailed,
            format!("Android virtual device {id} is not running"),
        )),
        RunningTarget::SingleNotConnected => Err(Error::new(
            ErrorCode::PreconditionFailed,
            format!("Android virtual device {id} is not ready in adb"),
        )),
        RunningTarget::Multiple => Err(Error::new(
            ErrorCode::PreconditionFailed,
            format!(
                "cannot {} while multiple instances of {id} are running",
                verb.action_phrase()
            ),
        )),
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_adb_snapshot(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    serial: &Serial,
    verb: SnapshotVerb,
    snapshot_id: &SnapshotId,
    command_timeout: Duration,
    events: &mpsc::UnboundedSender<Event>,
    cancellation: &CancellationToken,
) -> Result<(), Error> {
    let adb = tool_path(snapshot, &snapshot.tool_names.adb)?;
    let environment = drivers::ToolEnvironment::from(snapshot);
    let args = [
        "-s".to_owned(),
        serial.as_str().to_owned(),
        "emu".to_owned(),
        "avd".to_owned(),
        "snapshot".to_owned(),
        verb.subcommand().to_owned(),
        snapshot_id.as_str().to_owned(),
    ];
    let rendered_command = format!("adb {}", args.join(" "));
    let invocation = drivers::Invocation::adb(adb, args).with_environment(&environment);

    let output = backend
        .execute(invocation, cancellation, command_timeout)
        .await?;
    emit_output(events, &output);
    drivers::adb::parse_snapshot_command(&output, verb.label()).map_err(|mut error| {
        if let Some(ref mut diagnostic) = error.diagnostic {
            diagnostic.command = Some(rendered_command);
        }
        error
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{BoxFuture, ChildProcess};
    use model::{
        CpuArchitecture, Field, Host, Platform, PlatformPaths, ToolNames, ToolSource, ToolState,
        ToolStatus, ValueSource,
    };
    use process::CommandSpec;
    use std::{
        fs,
        path::{Path, PathBuf},
        sync::{
            atomic::{AtomicU64, Ordering},
            Mutex,
        },
        time::Duration,
    };

    static NEXT_ROOT: AtomicU64 = AtomicU64::new(1);

    struct FakeSnapshotBackend {
        avd_dir: PathBuf,
        running_serials: Vec<(String, String)>,
        boot_ready: bool,
        fail_ko: Option<String>,
        commands: Mutex<Vec<Vec<String>>>,
    }

    impl Backend for FakeSnapshotBackend {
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
            Ok(Some(PathBuf::from(
                "/sdk/emulator/qemu/darwin-aarch64/qemu-system-aarch64",
            )))
        }

        fn signal(&self, _pid: u32, _signal: platform::ProcessSignal) -> Result<(), Error> {
            unreachable!()
        }

        fn execute<'a>(
            &'a self,
            invocation: drivers::Invocation,
            cancellation: &'a CancellationToken,
            _timeout: Duration,
        ) -> BoxFuture<'a, Result<process::Output, Error>> {
            Box::pin(async move {
                check_cancelled(cancellation)?;
                let args = invocation.args;
                self.commands.lock().unwrap().push(args.clone());
                if args == ["devices", "-l"] {
                    let mut out = String::from("List of devices attached\n");
                    for (serial, state) in &self.running_serials {
                        out.push_str(&format!("{serial} {state} transport_id:1\n"));
                    }
                    return Ok(process::Output {
                        status: Some(0),
                        stdout: out,
                        stderr: String::new(),
                    });
                }
                if args.ends_with(&[
                    "shell".into(),
                    "getprop".into(),
                    "sys.boot_completed".into(),
                ]) {
                    return Ok(process::Output {
                        status: Some(0),
                        stdout: if self.boot_ready { "1\n" } else { "\n" }.into(),
                        stderr: String::new(),
                    });
                }
                if args.ends_with(&["shell".into(), "pm".into(), "path".into(), "android".into()]) {
                    return Ok(process::Output {
                        status: Some(0),
                        stdout: if self.boot_ready {
                            "package:/system/framework/framework-res.apk\n"
                        } else {
                            "\n"
                        }
                        .into(),
                        stderr: String::new(),
                    });
                }
                if let Some(ko) = &self.fail_ko {
                    return Ok(process::Output {
                        status: Some(0),
                        stdout: format!("KO: {ko}\n"),
                        stderr: String::new(),
                    });
                }
                if args.len() >= 7 && args[2] == "emu" && args[3] == "avd" && args[4] == "snapshot"
                {
                    let sub = args[5].as_str();
                    let snap_name = args[6].as_str();
                    let snap_dir = self.avd_dir.join("snapshots").join(snap_name);
                    match sub {
                        "save" => {
                            fs::create_dir_all(&snap_dir).unwrap();
                            fs::write(snap_dir.join("snapshot.pb"), "saved-state").unwrap();
                        }
                        "del" => {
                            let _ = fs::remove_dir_all(&snap_dir);
                        }
                        _ => {}
                    }
                    return Ok(process::Output {
                        status: Some(0),
                        stdout: "OK\n".into(),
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
    }

    fn temp_root(suffix: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "{}snapshots_{}_{}_{suffix}",
            model::test_avd_prefix(),
            std::process::id(),
            NEXT_ROOT.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn test_id(suffix: &str) -> AvdId {
        AvdId::new(format!("{}{suffix}", model::test_avd_prefix())).unwrap()
    }

    fn snapshot(root: &Path) -> EnvironmentSnapshot {
        EnvironmentSnapshot {
            host: Host {
                platform: Platform::MacOs,
                architecture: CpuArchitecture::Arm64,
                android_abi: Field::present("arm64-v8a".into()),
                supported: true,
            },
            paths: PlatformPaths {
                sdk_root: root.join("sdk"),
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
                name: "adb".into(),
                path: Some(PathBuf::from("/bin/adb")),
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

    fn configure_avd(snapshot: &EnvironmentSnapshot, id: &AvdId, running_ports: &[u16]) -> PathBuf {
        let dir = snapshot.paths.avd_root.join(format!("{id}.avd"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            snapshot.paths.avd_root.join(format!("{id}.ini")),
            format!("path={}\ntarget=android-36\n", dir.display()),
        )
        .unwrap();
        fs::write(dir.join("config.ini"), format!("AvdId={id}\n")).unwrap();
        fs::create_dir_all(&snapshot.paths.runtime_root).unwrap();
        for (idx, port) in running_ports.iter().enumerate() {
            let pid = 5000 + idx as u32;
            fs::write(
                snapshot.paths.runtime_root.join(format!("pid_{pid}.ini")),
                format!("avd.id={id}\nport.serial={port}\n"),
            )
            .unwrap();
        }
        dir
    }

    fn default_delete_policy() -> DeletePolicy {
        DeletePolicy {
            use_adb: true,
            allow_file_operations: true,
            timeouts: SnapshotTimeouts::default(),
        }
    }

    #[tokio::test]
    async fn saves_lists_loads_and_deletes_snapshots_online_and_offline() {
        let root = temp_root("lifecycle");
        let id = test_id("snap_lifecycle");
        let env_snapshot = snapshot(&root);
        let avd_dir = configure_avd(&env_snapshot, &id, &[5554]);
        fs::write(avd_dir.join("read-snapshot.txt"), "live-trace").unwrap();
        let backend = Arc::new(FakeSnapshotBackend {
            avd_dir: avd_dir.clone(),
            running_serials: vec![("emulator-5554".into(), "device".into())],
            boot_ready: true,
            fail_ko: None,
            commands: Mutex::new(Vec::new()),
        });
        let snap = SnapshotId::new("default_boot").unwrap();

        let (events, _rx) = mpsc::unbounded_channel();
        let saved = execute_online_with_backend(
            SnapshotVerb::Save,
            id.clone(),
            snap.clone(),
            env_snapshot.clone(),
            SnapshotTimeouts::default(),
            events,
            CancellationToken::new(),
            backend.clone(),
        )
        .await
        .unwrap();
        assert_eq!(
            saved,
            OperationResult::SnapshotSaved {
                id: id.clone(),
                snapshot: snap.clone()
            }
        );

        let listed = list(&env_snapshot, &id).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, snap);
        assert_eq!(listed[0].size_bytes.as_value(), Some(&11));

        let (events, _rx) = mpsc::unbounded_channel();
        let loaded = execute_online_with_backend(
            SnapshotVerb::Load,
            id.clone(),
            snap.clone(),
            env_snapshot.clone(),
            SnapshotTimeouts::default(),
            events,
            CancellationToken::new(),
            backend.clone(),
        )
        .await
        .unwrap();
        assert_eq!(
            loaded,
            OperationResult::SnapshotLoaded {
                id: id.clone(),
                snapshot: snap.clone()
            }
        );

        // Online delete uses adb emu avd snapshot del without touching live read-snapshot.txt
        let (events, _rx) = mpsc::unbounded_channel();
        let deleted_online = execute_delete_with_backend(
            id.clone(),
            snap.clone(),
            env_snapshot.clone(),
            default_delete_policy(),
            events,
            CancellationToken::new(),
            backend.clone(),
        )
        .await
        .unwrap();
        assert_eq!(
            deleted_online,
            OperationResult::SnapshotDeleted {
                id: id.clone(),
                snapshot: snap.clone()
            }
        );
        assert!(avd_dir.join("read-snapshot.txt").is_file());
        assert!(list(&env_snapshot, &id).await.unwrap().is_empty());

        // Offline delete without adb removes directory from disk directly when stopped,
        // and rejects when a live discovery record exists or file_operations is false
        let running_without_adb_err = execute_delete_with_backend(
            id.clone(),
            snap.clone(),
            env_snapshot.clone(),
            DeletePolicy {
                use_adb: false,
                allow_file_operations: true,
                timeouts: SnapshotTimeouts::default(),
            },
            mpsc::unbounded_channel().0,
            CancellationToken::new(),
            backend,
        )
        .await
        .unwrap_err();
        assert_eq!(running_without_adb_err.code, ErrorCode::DeviceRunning);

        fs::remove_dir_all(&env_snapshot.paths.runtime_root).unwrap();
        fs::create_dir_all(avd_dir.join("snapshots/offline_snap")).unwrap();
        fs::write(avd_dir.join("snapshots/offline_snap/snapshot.pb"), "data").unwrap();
        let offline_backend = Arc::new(FakeSnapshotBackend {
            avd_dir: avd_dir.clone(),
            running_serials: Vec::new(),
            boot_ready: false,
            fail_ko: None,
            commands: Mutex::new(Vec::new()),
        });
        let offline_snap = SnapshotId::new("offline_snap").unwrap();

        let policy_err = execute_delete_with_backend(
            id.clone(),
            offline_snap.clone(),
            env_snapshot.clone(),
            DeletePolicy {
                use_adb: false,
                allow_file_operations: false,
                timeouts: SnapshotTimeouts::default(),
            },
            mpsc::unbounded_channel().0,
            CancellationToken::new(),
            offline_backend.clone(),
        )
        .await
        .unwrap_err();
        assert_eq!(policy_err.code, ErrorCode::PreconditionFailed);

        let (events, _rx) = mpsc::unbounded_channel();
        let deleted_offline = execute_delete_with_backend(
            id.clone(),
            offline_snap.clone(),
            env_snapshot.clone(),
            DeletePolicy {
                use_adb: false,
                allow_file_operations: true,
                timeouts: SnapshotTimeouts::default(),
            },
            events,
            CancellationToken::new(),
            offline_backend,
        )
        .await
        .unwrap();
        assert_eq!(
            deleted_offline,
            OperationResult::SnapshotDeleted {
                id: id.clone(),
                snapshot: offline_snap
            }
        );
        assert!(list(&env_snapshot, &id).await.unwrap().is_empty());

        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn rejects_save_before_boot_readiness_stopped_or_multi_instance_and_maps_ko_errors() {
        let root = temp_root("errors");
        let id = test_id("snap_errors");
        let env_snapshot = snapshot(&root);
        let avd_dir = configure_avd(&env_snapshot, &id, &[]);
        let snap = SnapshotId::new("snap_one").unwrap();

        let stopped_backend = Arc::new(FakeSnapshotBackend {
            avd_dir: avd_dir.clone(),
            running_serials: Vec::new(),
            boot_ready: false,
            fail_ko: None,
            commands: Mutex::new(Vec::new()),
        });
        let (events, _rx) = mpsc::unbounded_channel();
        let stopped_err = execute_online_with_backend(
            SnapshotVerb::Save,
            id.clone(),
            snap.clone(),
            env_snapshot.clone(),
            SnapshotTimeouts::default(),
            events,
            CancellationToken::new(),
            stopped_backend,
        )
        .await
        .unwrap_err();
        assert_eq!(stopped_err.code, ErrorCode::PreconditionFailed);

        // Connected in adb ("device") but Android not yet boot-ready: save rejected, load allowed
        configure_avd(&env_snapshot, &id, &[5554]);
        let booting_backend = Arc::new(FakeSnapshotBackend {
            avd_dir: avd_dir.clone(),
            running_serials: vec![("emulator-5554".into(), "device".into())],
            boot_ready: false,
            fail_ko: None,
            commands: Mutex::new(Vec::new()),
        });
        let booting_save_err = execute_online_with_backend(
            SnapshotVerb::Save,
            id.clone(),
            snap.clone(),
            env_snapshot.clone(),
            SnapshotTimeouts::default(),
            mpsc::unbounded_channel().0,
            CancellationToken::new(),
            booting_backend.clone(),
        )
        .await
        .unwrap_err();
        assert_eq!(booting_save_err.code, ErrorCode::PreconditionFailed);

        let booting_load = execute_online_with_backend(
            SnapshotVerb::Load,
            id.clone(),
            snap.clone(),
            env_snapshot.clone(),
            SnapshotTimeouts::default(),
            mpsc::unbounded_channel().0,
            CancellationToken::new(),
            booting_backend,
        )
        .await
        .unwrap();
        assert!(matches!(
            booting_load,
            OperationResult::SnapshotLoaded { .. }
        ));

        // Multi-instance rejection
        configure_avd(&env_snapshot, &id, &[5554, 5556]);
        let multi_backend = Arc::new(FakeSnapshotBackend {
            avd_dir: avd_dir.clone(),
            running_serials: vec![
                ("emulator-5554".into(), "device".into()),
                ("emulator-5556".into(), "device".into()),
            ],
            boot_ready: true,
            fail_ko: None,
            commands: Mutex::new(Vec::new()),
        });
        let (events, _rx) = mpsc::unbounded_channel();
        let multi_err = execute_online_with_backend(
            SnapshotVerb::Load,
            id.clone(),
            snap.clone(),
            env_snapshot.clone(),
            SnapshotTimeouts::default(),
            events,
            CancellationToken::new(),
            multi_backend,
        )
        .await
        .unwrap_err();
        assert_eq!(multi_err.code, ErrorCode::PreconditionFailed);

        // Single running instance returning KO includes rendered adb command in diagnostic,
        // and failed save removes any empty snapshot directory created before failure
        fs::remove_dir_all(&env_snapshot.paths.runtime_root).unwrap();
        configure_avd(&env_snapshot, &id, &[5554]);
        let empty_snap_dir = avd_dir.join("snapshots/snap_one");
        fs::create_dir_all(&empty_snap_dir).unwrap();
        let ko_backend = Arc::new(FakeSnapshotBackend {
            avd_dir,
            running_serials: vec![("emulator-5554".into(), "device".into())],
            boot_ready: true,
            fail_ko: Some("failed to save snapshot 'snap_one'".into()),
            commands: Mutex::new(Vec::new()),
        });
        let (events, _rx) = mpsc::unbounded_channel();
        let ko_err = execute_online_with_backend(
            SnapshotVerb::Save,
            id,
            snap,
            env_snapshot,
            SnapshotTimeouts::default(),
            events,
            CancellationToken::new(),
            ko_backend,
        )
        .await
        .unwrap_err();
        assert_eq!(ko_err.code, ErrorCode::PreconditionFailed);
        assert_eq!(ko_err.failed_step.as_deref(), Some("save_snapshot"));
        assert!(!empty_snap_dir.exists());
        assert_eq!(
            ko_err
                .diagnostic
                .as_ref()
                .and_then(|d| d.command.as_deref()),
            Some("adb -s emulator-5554 emu avd snapshot save snap_one")
        );

        fs::remove_dir_all(root).unwrap();
    }
}
