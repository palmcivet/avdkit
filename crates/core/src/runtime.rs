use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Seek, SeekFrom},
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, SystemTime},
};

use model::{
    AvdId, BootStatus, CapabilityId, Diagnostic, EmulatorLogs, EnvironmentSnapshot, Error,
    ErrorCode, Event, Field, OperationResult, PackageId, Reason, ReasonCode, Remedy,
    RunningInstance, Serial, StartOptions,
};
use process::CancellationToken;
use tokio::{sync::mpsc, time::Instant};

use crate::{
    backend::{blocking, tool_path, Backend, RealBackend},
    operation::{finish_step as send_finished, start_step as send_started},
};

pub(crate) const ADB_QUERY_TIMEOUT: Duration = Duration::from_secs(5);
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(15);
const ADB_CONNECT_TIMEOUT: Duration = Duration::from_secs(60);
const BOOT_TIMEOUT: Duration = Duration::from_secs(300);
const STOP_TIMEOUT: Duration = Duration::from_secs(10);
const SIGNAL_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(250);
const FIRST_CONSOLE_PORT: u16 = 5554;
const LAST_CONSOLE_PORT: u16 = 5584;
const DEFAULT_LOG_TAIL_LINES: u32 = 200;
const MIN_LOG_TAIL_BYTES: u64 = 64 * 1024;
const MAX_LOG_TAIL_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Clone, Copy)]
pub(crate) struct LifecycleTimeouts {
    pub(crate) adb_query: Duration,
    discovery: Duration,
    adb_connect: Duration,
    boot: Duration,
    stop: Duration,
    signal: Duration,
    poll: Duration,
}

const PRESET_TIMEOUTS: LifecycleTimeouts = LifecycleTimeouts {
    adb_query: ADB_QUERY_TIMEOUT,
    discovery: DISCOVERY_TIMEOUT,
    adb_connect: ADB_CONNECT_TIMEOUT,
    boot: BOOT_TIMEOUT,
    stop: STOP_TIMEOUT,
    signal: SIGNAL_TIMEOUT,
    poll: POLL_INTERVAL,
};

impl LifecycleTimeouts {
    pub(crate) fn from_config(timeouts: &model::Timeouts) -> Self {
        let mut resolved = PRESET_TIMEOUTS;
        if let Some(command_seconds) = timeouts.command_seconds {
            resolved.adb_query = Duration::from_secs(command_seconds);
        }
        if let Some(boot_seconds) = timeouts.boot_seconds {
            let boot = Duration::from_secs(boot_seconds);
            resolved.boot = boot;
            resolved.discovery = resolved.discovery.min(boot);
            resolved.adb_connect = resolved.adb_connect.min(boot);
        }
        if let Some(stop_seconds) = timeouts.stop_seconds {
            resolved.stop = Duration::from_secs(stop_seconds);
        }
        resolved
    }
}

#[derive(Debug, Clone)]
struct DiscoveryRecord {
    id: AvdId,
    serial: String,
    pid: u32,
    elapsed: Option<Duration>,
}

#[derive(Debug, Clone)]
struct DiscoveredInstance {
    id: AvdId,
    serial: Serial,
    pid: Field<u32>,
    state: String,
    elapsed: Option<Duration>,
}

impl DiscoveredInstance {
    fn into_public(self) -> RunningInstance {
        RunningInstance {
            id: self.id,
            serial: Field::present(self.serial),
            pid: self.pid,
        }
    }
}

struct RuntimeProbe {
    instances: Vec<DiscoveredInstance>,
    records: Vec<DiscoveryRecord>,
}

impl RuntimeProbe {
    fn for_device(&self, id: &AvdId) -> (Vec<&DiscoveredInstance>, Vec<&DiscoveryRecord>) {
        let instances = self
            .instances
            .iter()
            .filter(|instance| &instance.id == id)
            .collect::<Vec<_>>();
        let unattached = self
            .records
            .iter()
            .filter(|record| {
                &record.id == id
                    && !instances
                        .iter()
                        .any(|instance| instance.serial.as_str() == record.serial)
            })
            .collect::<Vec<_>>();
        (instances, unattached)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RunningTarget {
    Stopped,
    SingleConnected(Serial),
    SingleNotConnected,
    Multiple,
}

enum StartPhase {
    Discovery,
    Adb(Serial),
    Boot(Serial),
}

static RESERVED_PORTS: OnceLock<Mutex<BTreeSet<u16>>> = OnceLock::new();

struct ReservedPort(u16);

impl Drop for ReservedPort {
    fn drop(&mut self) {
        if let Ok(mut reserved) = RESERVED_PORTS
            .get_or_init(|| Mutex::new(BTreeSet::new()))
            .lock()
        {
            reserved.remove(&self.0);
        }
    }
}

#[derive(Clone, Copy)]
struct StopStrategy {
    use_adb: bool,
    metrics: model::AndroidCliMetrics,
}

struct StartedProcessGuard {
    backend: Arc<dyn Backend>,
    pid: u32,
    armed: bool,
}

impl StartedProcessGuard {
    fn new(backend: Arc<dyn Backend>, pid: u32) -> Self {
        Self {
            backend,
            pid,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for StartedProcessGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = self.backend.signal(self.pid, platform::ProcessSignal::Kill);
        }
    }
}

pub(crate) async fn running(
    snapshot: &EnvironmentSnapshot,
    timeouts: LifecycleTimeouts,
) -> Result<Vec<RunningInstance>, Error> {
    let cancellation = CancellationToken::new();
    discover(
        &RealBackend::new(),
        snapshot,
        timeouts.adb_query,
        &cancellation,
    )
    .await
    .map(|instances| {
        instances
            .into_iter()
            .map(DiscoveredInstance::into_public)
            .collect()
    })
}

pub(crate) async fn boot_status(
    snapshot: &EnvironmentSnapshot,
    id: &AvdId,
    timeouts: LifecycleTimeouts,
) -> Result<BootStatus, Error> {
    let cancellation = CancellationToken::new();
    boot_status_with_backend(&RealBackend::new(), snapshot, id, &cancellation, timeouts).await
}

pub(crate) async fn emulator_logs(
    snapshot: &EnvironmentSnapshot,
    id: &AvdId,
    tail_lines: Option<u32>,
) -> Result<EmulatorLogs, Error> {
    if tail_lines == Some(0) {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "tail_lines must be greater than zero",
        ));
    }
    let max_lines = tail_lines.unwrap_or(DEFAULT_LOG_TAIL_LINES) as usize;
    let id = id.clone();
    let avd_root = snapshot.paths.avd_root.clone();
    let user_root = snapshot.paths.user_root.clone();
    let logs_root = snapshot.paths.data_root.join("logs");
    blocking(move || read_emulator_logs(&avd_root, &user_root, &logs_root, id, max_lines)).await
}

pub(crate) async fn start(
    id: AvdId,
    options: StartOptions,
    snapshot: EnvironmentSnapshot,
    timeouts: LifecycleTimeouts,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
) -> Result<OperationResult, Error> {
    start_with_backend(
        id,
        options,
        snapshot,
        events,
        cancellation,
        Arc::new(RealBackend::new()),
        timeouts,
    )
    .await
}

pub(crate) async fn stop(
    id: AvdId,
    snapshot: EnvironmentSnapshot,
    use_adb: bool,
    metrics: model::AndroidCliMetrics,
    timeouts: LifecycleTimeouts,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
) -> Result<OperationResult, Error> {
    stop_matching(
        Some(&id),
        &snapshot,
        StopStrategy { use_adb, metrics },
        &events,
        &cancellation,
        &RealBackend::new(),
        timeouts,
    )
    .await?;
    Ok(OperationResult::DeviceStopped { id })
}

pub(crate) async fn stop_all(
    snapshot: EnvironmentSnapshot,
    use_adb: bool,
    metrics: model::AndroidCliMetrics,
    timeouts: LifecycleTimeouts,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
) -> Result<OperationResult, Error> {
    let ids = stop_matching(
        None,
        &snapshot,
        StopStrategy { use_adb, metrics },
        &events,
        &cancellation,
        &RealBackend::new(),
        timeouts,
    )
    .await?;
    Ok(OperationResult::DevicesStopped { ids })
}

pub(crate) async fn has_live_discovery_record(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    id: &AvdId,
) -> Result<bool, Error> {
    Ok(discovery_records(snapshot, backend)
        .await?
        .iter()
        .any(|record| &record.id == id))
}

pub(crate) async fn is_instance_ready(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    serial: &Serial,
    adb_query: Duration,
    cancellation: &CancellationToken,
) -> Result<bool, Error> {
    readiness(backend, snapshot, serial.as_str(), adb_query, cancellation).await
}

pub(crate) async fn is_running(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    id: &AvdId,
    adb_query: Duration,
    cancellation: &CancellationToken,
) -> Result<bool, Error> {
    let records = discovery_records(snapshot, backend).await?;
    if records.iter().any(|record| &record.id == id) {
        return Ok(true);
    }
    Ok(
        discover_with_records(backend, snapshot, &records, adb_query, cancellation)
            .await?
            .iter()
            .any(|instance| &instance.id == id),
    )
}

pub(crate) async fn resolve_running_target(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    id: &AvdId,
    adb_query: Duration,
    cancellation: &CancellationToken,
) -> Result<RunningTarget, Error> {
    let probe = probe_runtime(backend, snapshot, adb_query, cancellation).await?;
    let (instances, unattached) = probe.for_device(id);
    let total = instances.len() + unattached.len();
    Ok(match total {
        0 => RunningTarget::Stopped,
        1 => match instances.first() {
            Some(instance) if instance.state == "device" => {
                RunningTarget::SingleConnected(instance.serial.clone())
            }
            _ => RunningTarget::SingleNotConnected,
        },
        _ => RunningTarget::Multiple,
    })
}

async fn discover(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    adb_query: Duration,
    cancellation: &CancellationToken,
) -> Result<Vec<DiscoveredInstance>, Error> {
    Ok(probe_runtime(backend, snapshot, adb_query, cancellation)
        .await?
        .instances)
}

async fn probe_runtime(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    adb_query: Duration,
    cancellation: &CancellationToken,
) -> Result<RuntimeProbe, Error> {
    let records = discovery_records(snapshot, backend).await?;
    let instances =
        discover_with_records(backend, snapshot, &records, adb_query, cancellation).await?;
    Ok(RuntimeProbe { instances, records })
}

async fn adb_devices(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    adb_query: Duration,
    cancellation: &CancellationToken,
) -> Result<Vec<drivers::adb::Device>, Error> {
    let adb = tool_path(snapshot, model::TOOL_ADB)?;
    let environment = drivers::ToolEnvironment::from(snapshot);
    let output = backend
        .execute(
            drivers::Invocation::adb(adb, ["devices".into(), "-l".into()])
                .with_environment(&environment),
            cancellation,
            adb_query,
        )
        .await?;
    drivers::adb::parse_devices(&output)
}

async fn discover_with_records(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    records: &[DiscoveryRecord],
    adb_query: Duration,
    cancellation: &CancellationToken,
) -> Result<Vec<DiscoveredInstance>, Error> {
    let devices = adb_devices(backend, snapshot, adb_query, cancellation).await?;
    let mut instances = Vec::new();
    for device in devices
        .into_iter()
        .filter(|device| device.serial.starts_with("emulator-"))
    {
        let record = records
            .iter()
            .find(|record| record.serial == device.serial)
            .cloned();
        let identity = if let Some(record) = record {
            Some((record.id, Field::present(record.pid), record.elapsed))
        } else if device.state == "device" {
            resolve_name(backend, snapshot, &device.serial, adb_query, cancellation)
                .await?
                .map(|id| (id, Field::Unavailable, None))
        } else {
            None
        };
        let Some((id, pid, elapsed)) = identity else {
            continue;
        };
        let serial = Serial::new(device.serial).map_err(Error::from)?;
        instances.push(DiscoveredInstance {
            id,
            serial,
            pid,
            state: device.state,
            elapsed,
        });
    }
    instances.sort_by(|left, right| {
        left.id
            .as_str()
            .cmp(right.id.as_str())
            .then_with(|| left.serial.as_str().cmp(right.serial.as_str()))
    });
    Ok(instances)
}

async fn resolve_name(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    serial: &str,
    adb_query: Duration,
    cancellation: &CancellationToken,
) -> Result<Option<AvdId>, Error> {
    let adb = tool_path(snapshot, model::TOOL_ADB)?;
    let environment = drivers::ToolEnvironment::from(snapshot);
    let property = backend
        .execute(
            drivers::Invocation::adb(
                adb.clone(),
                [
                    "-s".into(),
                    serial.into(),
                    "shell".into(),
                    "getprop".into(),
                    "ro.boot.qemu.avd_name".into(),
                ],
            )
            .with_environment(&environment),
            cancellation,
            adb_query,
        )
        .await;
    match property {
        Ok(output) => {
            if let Some(id) = drivers::adb::parse_avd_name(&output)? {
                return Ok(Some(id));
            }
        }
        Err(error) if error.code == ErrorCode::Timeout => {}
        Err(error) => return Err(error),
    }
    let console = backend
        .execute(
            drivers::Invocation::adb(
                adb,
                [
                    "-s".into(),
                    serial.into(),
                    "emu".into(),
                    "avd".into(),
                    "name".into(),
                ],
            )
            .with_environment(&environment),
            cancellation,
            adb_query.min(Duration::from_secs(2)),
        )
        .await;
    match console {
        Ok(output) => drivers::adb::parse_avd_name(&output),
        Err(error) if matches!(error.code, ErrorCode::Timeout) => Ok(None),
        Err(error) => Err(error),
    }
}

async fn boot_status_with_backend(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    id: &AvdId,
    cancellation: &CancellationToken,
    timeouts: LifecycleTimeouts,
) -> Result<BootStatus, Error> {
    let probe = probe_runtime(backend, snapshot, timeouts.adb_query, cancellation).await?;
    let (instances, unattached_records) = probe.for_device(id);
    if instances.is_empty() && unattached_records.is_empty() {
        return Ok(BootStatus::Offline);
    }

    let mut any_stuck = unattached_records.iter().any(|record| {
        record
            .elapsed
            .is_some_and(|age| age >= timeouts.adb_connect)
    });
    let mut any_booting = unattached_records.iter().any(|record| {
        record
            .elapsed
            .map_or(true, |age| age < timeouts.adb_connect)
    });

    for instance in instances {
        if instance.state == "device" {
            if readiness(
                backend,
                snapshot,
                instance.serial.as_str(),
                timeouts.adb_query,
                cancellation,
            )
            .await?
            {
                continue;
            }
            if instance.elapsed.is_some_and(|age| age >= timeouts.boot) {
                any_stuck = true;
            } else {
                any_booting = true;
            }
        } else if instance
            .elapsed
            .is_some_and(|age| age >= timeouts.adb_connect)
        {
            any_stuck = true;
        } else {
            any_booting = true;
        }
    }

    Ok(if any_stuck {
        BootStatus::Stuck
    } else if any_booting {
        BootStatus::Booting
    } else {
        BootStatus::Ready
    })
}

async fn readiness(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    serial: &str,
    adb_query: Duration,
    cancellation: &CancellationToken,
) -> Result<bool, Error> {
    let adb = tool_path(snapshot, model::TOOL_ADB)?;
    let environment = drivers::ToolEnvironment::from(snapshot);
    let boot = backend
        .execute(
            drivers::Invocation::adb(
                adb.clone(),
                [
                    "-s".into(),
                    serial.into(),
                    "shell".into(),
                    "getprop".into(),
                    "sys.boot_completed".into(),
                ],
            )
            .with_environment(&environment),
            cancellation,
            adb_query,
        )
        .await;
    let boot = match boot {
        Ok(output) => output,
        Err(error) if error.code == ErrorCode::Cancelled => return Err(error),
        Err(_) => return Ok(false),
    };
    if !drivers::adb::boot_completed(&boot) {
        return Ok(false);
    }
    let packages = backend
        .execute(
            drivers::Invocation::adb(
                adb,
                [
                    "-s".into(),
                    serial.into(),
                    "shell".into(),
                    "pm".into(),
                    "path".into(),
                    "android".into(),
                ],
            )
            .with_environment(&environment),
            cancellation,
            adb_query,
        )
        .await;
    match packages {
        Ok(output) => Ok(drivers::adb::package_manager_ready(&output)),
        Err(error) if error.code == ErrorCode::Cancelled => Err(error),
        Err(_) => Ok(false),
    }
}

async fn start_with_backend(
    id: AvdId,
    options: StartOptions,
    snapshot: EnvironmentSnapshot,
    events: mpsc::UnboundedSender<Event>,
    cancellation: CancellationToken,
    backend: Arc<dyn Backend>,
    timeouts: LifecycleTimeouts,
) -> Result<OperationResult, Error> {
    if !options.multi_instance
        && is_running(
            backend.as_ref(),
            &snapshot,
            &id,
            timeouts.adb_query,
            &cancellation,
        )
        .await?
    {
        if options.is_default() {
            return wait_for_running_instance(
                backend.as_ref(),
                &snapshot,
                &id,
                &events,
                &cancellation,
                timeouts,
            )
            .await;
        }
        return Err(Error::new(
            ErrorCode::DeviceRunning,
            format!("Android virtual device {id} is already running"),
        ));
    }
    let avd_root = snapshot.paths.avd_root.clone();
    let user_root = snapshot.paths.user_root.clone();
    let id_for_check = id.clone();
    let requested_snapshot = options.snapshot.clone();
    let (avd_directory, configured_image) = blocking(move || {
        let store = avdfs::AvdStore::new(avd_root, user_root);
        let metadata = store.get(&id_for_check)?;
        if let Some(ref snapshot_id) = requested_snapshot {
            if !store.has_snapshot(&id_for_check, snapshot_id)? {
                return Err(Error::new(
                    ErrorCode::PreconditionFailed,
                    format!(
                        "snapshot {snapshot_id} was not found for Android virtual device {id_for_check}"
                    ),
                ));
            }
        }
        Ok((metadata.directory, metadata.image))
    })
    .await?;

    let mut reserved_port = if options.multi_instance {
        Some(
            allocate_console_port(
                backend.as_ref(),
                &snapshot,
                timeouts.adb_query,
                &cancellation,
            )
            .await?,
        )
    } else {
        None
    };
    let allocated_port = reserved_port.as_ref().map(|reserved| reserved.0);

    let emulator = tool_path(&snapshot, model::TOOL_EMULATOR)?;
    let environment = drivers::ToolEnvironment::from(&snapshot);
    let device_log_root = snapshot.paths.data_root.join("logs").join(id.as_str());
    let log_directory = allocated_port.map_or_else(
        || device_log_root.clone(),
        |port| device_log_root.join(format!("port-{port}")),
    );
    let stdout_path = log_directory.join("stdout.log");
    let stderr_path = log_directory.join("stderr.log");
    blocking({
        let log_directory = log_directory.clone();
        move || fs::create_dir_all(&log_directory).map_err(|error| io_error(&log_directory, error))
    })
    .await?;

    send_started(&events, "launch", "launch emulator in a detached session");
    let args = emulator_args(&id, &options, allocated_port);
    let invocation = drivers::Invocation::emulator(emulator.clone(), args.clone())
        .with_environment(&environment);
    let mut child = backend.spawn_detached(
        invocation.command(),
        &stdout_path,
        &stderr_path,
        &cancellation,
    )?;
    let launched_pid = child.id();
    let mut process_guard = StartedProcessGuard::new(Arc::clone(&backend), launched_pid);
    send_finished(
        &events,
        "launch",
        format!("emulator process {launched_pid} started"),
    );

    let fail_context = LaunchFailureContext {
        id: &id,
        args: &args,
        emulator_path: &emulator,
        avd_directory: &avd_directory,
        configured_image: configured_image.as_ref(),
        stdout_path: &stdout_path,
        stderr_path: &stderr_path,
        launched_pid,
    };

    let started = Instant::now();
    let mut phase = StartPhase::Discovery;
    send_started(
        &events,
        "wait_discovery",
        "wait for emulator discovery file",
    );
    loop {
        if cancellation.is_cancelled() {
            return Err(Error::new(ErrorCode::Cancelled, "emulator start cancelled"));
        }
        if let Some(status) = child.try_exit()? {
            return Err(classify_startup_failure(
                backend.as_ref(),
                &snapshot,
                &fail_context,
                StartupTermination::Exited(status),
                timeouts.adb_query,
                &cancellation,
            )
            .await);
        }

        if let StartPhase::Discovery = phase {
            let records = discovery_records(&snapshot, backend.as_ref()).await?;
            if let Some(record) = records
                .into_iter()
                .find(|record| record.id == id && record.pid == launched_pid)
            {
                let serial = Serial::new(record.serial).map_err(Error::from)?;
                let _ = reserved_port.take();
                send_finished(&events, "wait_discovery", "discovery file is live");
                send_started(&events, "wait_adb", "wait for adb connection");
                phase = StartPhase::Adb(serial);
            } else if started.elapsed() >= timeouts.discovery {
                return Err(classify_startup_failure(
                    backend.as_ref(),
                    &snapshot,
                    &fail_context,
                    StartupTermination::DiscoveryTimedOut,
                    timeouts.adb_query,
                    &cancellation,
                )
                .await);
            }
        }

        if let StartPhase::Adb(ref serial) | StartPhase::Boot(ref serial) = phase {
            let serial = serial.clone();
            let devices = adb_devices(
                backend.as_ref(),
                &snapshot,
                timeouts.adb_query,
                &cancellation,
            )
            .await?;
            if let Some(device) = devices
                .into_iter()
                .find(|device| device.serial == serial.as_str())
            {
                if matches!(phase, StartPhase::Adb(_)) {
                    send_finished(&events, "wait_adb", "emulator appeared in adb");
                    send_started(&events, "wait_boot", "wait for Android boot readiness");
                    phase = StartPhase::Boot(serial.clone());
                }
                if device.state == "device"
                    && readiness(
                        backend.as_ref(),
                        &snapshot,
                        serial.as_str(),
                        timeouts.adb_query,
                        &cancellation,
                    )
                    .await?
                {
                    send_finished(&events, "wait_boot", "Android is ready");
                    process_guard.disarm();
                    return Ok(OperationResult::DeviceStarted {
                        instance: RunningInstance {
                            id,
                            serial: Field::present(serial),
                            pid: Field::present(launched_pid),
                        },
                    });
                }
            } else if matches!(phase, StartPhase::Adb(_))
                && started.elapsed() >= timeouts.adb_connect
            {
                return Err(classify_startup_failure(
                    backend.as_ref(),
                    &snapshot,
                    &fail_context,
                    StartupTermination::AdbConnectTimedOut,
                    timeouts.adb_query,
                    &cancellation,
                )
                .await);
            }
            if matches!(phase, StartPhase::Boot(_)) && started.elapsed() >= timeouts.boot {
                return Err(classify_startup_failure(
                    backend.as_ref(),
                    &snapshot,
                    &fail_context,
                    StartupTermination::BootTimedOut,
                    timeouts.adb_query,
                    &cancellation,
                )
                .await);
            }
        }

        tokio::time::sleep(timeouts.poll).await;
    }
}

fn emulator_args(id: &AvdId, options: &StartOptions, port: Option<u16>) -> Vec<String> {
    let mut args = vec!["-avd".into(), id.as_str().to_owned()];
    if let Some(port) = port {
        args.push("-port".into());
        args.push(port.to_string());
    }
    if let Some(snapshot) = &options.snapshot {
        args.push("-snapshot".into());
        args.push(snapshot.as_str().to_owned());
    }
    if options.cold {
        args.push("-no-snapshot-load".into());
    }
    if options.no_snapshot_save {
        args.push("-no-snapshot-save".into());
    }
    if options.wipe_data {
        args.push("-wipe-data".into());
    }
    if options.headless {
        args.push("-no-window".into());
    }
    if options.multi_instance {
        args.push("-read-only".into());
    }
    args
}

async fn allocate_console_port(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    adb_query: Duration,
    cancellation: &CancellationToken,
) -> Result<ReservedPort, Error> {
    let devices = adb_devices(backend, snapshot, adb_query, cancellation).await?;
    let records = discovery_records(snapshot, backend).await?;
    let used_ports = devices
        .iter()
        .map(|device| device.serial.as_str())
        .chain(records.iter().map(|record| record.serial.as_str()))
        .filter_map(parse_serial_port)
        .collect::<BTreeSet<_>>();
    blocking(move || select_free_console_port(&used_ports)).await
}

fn select_free_console_port(used_ports: &BTreeSet<u16>) -> Result<ReservedPort, Error> {
    let mut reserved = RESERVED_PORTS
        .get_or_init(|| Mutex::new(BTreeSet::new()))
        .lock()
        .map_err(|_| Error::new(ErrorCode::Internal, "port reservation lock is poisoned"))?;
    let port = (FIRST_CONSOLE_PORT..=LAST_CONSOLE_PORT)
        .step_by(2)
        .find(|port| {
            !used_ports.contains(port) && !reserved.contains(port) && is_port_pair_free(*port)
        })
        .ok_or_else(|| {
            Error::new(
                ErrorCode::PreconditionFailed,
                format!(
                    "no free emulator console port pair available in {FIRST_CONSOLE_PORT}..={LAST_CONSOLE_PORT}"
                ),
            )
        })?;
    reserved.insert(port);
    Ok(ReservedPort(port))
}

fn is_port_pair_free(console_port: u16) -> bool {
    let Ok(_console) = TcpListener::bind((Ipv4Addr::LOCALHOST, console_port)) else {
        return false;
    };
    TcpListener::bind((Ipv4Addr::LOCALHOST, console_port + 1)).is_ok()
}

fn parse_serial_port(serial: &str) -> Option<u16> {
    serial
        .strip_prefix("emulator-")
        .unwrap_or(serial)
        .parse::<u16>()
        .ok()
}

async fn wait_for_running_instance(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    id: &AvdId,
    events: &mpsc::UnboundedSender<Event>,
    cancellation: &CancellationToken,
    timeouts: LifecycleTimeouts,
) -> Result<OperationResult, Error> {
    send_started(
        events,
        "wait_boot",
        "wait for the running emulator to become ready",
    );
    let deadline = Instant::now() + timeouts.boot;
    loop {
        if cancellation.is_cancelled() {
            return Err(Error::new(ErrorCode::Cancelled, "emulator start cancelled"));
        }
        let probe = probe_runtime(backend, snapshot, timeouts.adb_query, cancellation).await?;
        if let Some(instance) = probe
            .instances
            .into_iter()
            .find(|instance| &instance.id == id)
        {
            if instance.state == "device"
                && readiness(
                    backend,
                    snapshot,
                    instance.serial.as_str(),
                    timeouts.adb_query,
                    cancellation,
                )
                .await?
            {
                send_finished(events, "wait_boot", "Android is ready");
                return Ok(OperationResult::DeviceStarted {
                    instance: instance.into_public(),
                });
            }
        } else if !probe.records.iter().any(|record| &record.id == id) {
            return Err(Error::new(
                ErrorCode::LaunchFailed,
                format!("emulator for {id} stopped before Android was ready"),
            ));
        }
        if Instant::now() >= deadline {
            return Err(Error::new(
                ErrorCode::Timeout,
                "timed out waiting for Android to boot",
            ));
        }
        tokio::time::sleep(timeouts.poll).await;
    }
}

async fn stop_matching(
    target: Option<&AvdId>,
    snapshot: &EnvironmentSnapshot,
    strategy: StopStrategy,
    events: &mpsc::UnboundedSender<Event>,
    cancellation: &CancellationToken,
    backend: &dyn Backend,
    timeouts: LifecycleTimeouts,
) -> Result<Vec<AvdId>, Error> {
    let (ids, serials, records) = if strategy.use_adb {
        let probe = probe_runtime(backend, snapshot, timeouts.adb_query, cancellation).await?;
        let instances = probe
            .instances
            .into_iter()
            .filter(|instance| target.map_or(true, |id| &instance.id == id))
            .collect::<Vec<_>>();
        let records = probe
            .records
            .into_iter()
            .filter(|record| target.map_or(true, |id| &record.id == id))
            .collect::<Vec<_>>();
        if instances.is_empty() && records.is_empty() {
            return Ok(Vec::new());
        }
        let ids = unique_ids(
            instances
                .iter()
                .map(|instance| &instance.id)
                .chain(records.iter().map(|record| &record.id)),
        );
        let serials = instances
            .iter()
            .map(|instance| instance.serial.as_str().to_owned())
            .collect::<Vec<_>>();
        send_started(events, "stop", "request emulator shutdown through adb");
        request_adb_kill(
            backend,
            snapshot,
            &serials,
            timeouts.adb_query,
            events,
            cancellation,
        )
        .await?;
        send_finished(events, "stop", "shutdown request sent");
        (ids, serials, records)
    } else {
        let records = discovery_records(snapshot, backend)
            .await?
            .into_iter()
            .filter(|record| target.map_or(true, |id| &record.id == id))
            .collect::<Vec<_>>();
        if records.is_empty() {
            return Ok(Vec::new());
        }
        let ids = unique_ids(records.iter().map(|record| &record.id));
        send_started(
            events,
            "stop",
            "request emulator shutdown through Android CLI",
        );
        request_android_cli_stop(
            backend,
            snapshot,
            strategy.metrics,
            &ids,
            events,
            cancellation,
            timeouts.stop,
        )
        .await?;
        send_finished(events, "stop", "shutdown request completed");
        (ids, Vec::new(), records)
    };

    let forced_ids = wait_then_force(
        backend,
        snapshot,
        &serials,
        &records,
        events,
        cancellation,
        timeouts,
    )
    .await?;
    if !forced_ids.is_empty() {
        invalidate_quick_boot_snapshots(snapshot, &forced_ids, events).await;
    }
    Ok(ids)
}

async fn invalidate_quick_boot_snapshots(
    snapshot: &EnvironmentSnapshot,
    ids: &[AvdId],
    events: &mpsc::UnboundedSender<Event>,
) {
    let avd_root = snapshot.paths.avd_root.clone();
    let user_root = snapshot.paths.user_root.clone();
    let ids = ids.to_vec();
    if let Ok(warnings) = blocking(move || {
        let store = avdfs::AvdStore::new(avd_root, user_root);
        let mut warnings = Vec::new();
        for id in ids {
            match store.invalidate_quick_boot(&id) {
                Ok(()) => {}
                Err(error) if error.code == ErrorCode::DeviceNotFound => {}
                Err(error) => warnings.push(format!(
                    "failed to invalidate quick-boot snapshot for {id}: {error}"
                )),
            }
        }
        Ok(warnings)
    })
    .await
    {
        for message in warnings {
            let _ = events.send(Event::Warning { message });
        }
    }
}

fn unique_ids<'a>(iter: impl Iterator<Item = &'a AvdId>) -> Vec<AvdId> {
    let mut ids = iter.cloned().collect::<Vec<_>>();
    ids.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    ids.dedup();
    ids
}

async fn request_adb_kill(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    serials: &[String],
    adb_query: Duration,
    events: &mpsc::UnboundedSender<Event>,
    cancellation: &CancellationToken,
) -> Result<(), Error> {
    if serials.is_empty() {
        return Ok(());
    }
    let adb = tool_path(snapshot, model::TOOL_ADB)?;
    let environment = drivers::ToolEnvironment::from(snapshot);
    for serial in serials {
        let output = backend
            .execute(
                drivers::Invocation::adb(
                    adb.clone(),
                    ["-s".into(), serial.clone(), "emu".into(), "kill".into()],
                )
                .with_environment(&environment),
                cancellation,
                adb_query,
            )
            .await;
        match output {
            Ok(output) if drivers::adb::emu_kill_succeeded(&output) => {}
            Ok(_) => {
                let _ = events.send(Event::Warning {
                    message: format!("adb did not confirm shutdown for {serial}"),
                });
            }
            Err(error) if error.code == ErrorCode::Cancelled => return Err(error),
            Err(error) => {
                let _ = events.send(Event::Warning {
                    message: format!("adb shutdown request failed for {serial}: {error}"),
                });
            }
        }
    }
    Ok(())
}

async fn request_android_cli_stop(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    metrics: model::AndroidCliMetrics,
    ids: &[AvdId],
    events: &mpsc::UnboundedSender<Event>,
    cancellation: &CancellationToken,
    stop_timeout: Duration,
) -> Result<(), Error> {
    let android = tool_path(snapshot, model::TOOL_ANDROID)?;
    let environment = drivers::ToolEnvironment::from(snapshot);
    for id in ids {
        let output = backend
            .execute(
                drivers::Invocation::android(
                    android.clone(),
                    &snapshot.paths.sdk_root,
                    metrics,
                    ["emulator".into(), "stop".into(), id.as_str().into()],
                )
                .with_environment(&environment),
                cancellation,
                stop_timeout,
            )
            .await;
        match output {
            Ok(output) => {
                if let Err(error) = drivers::android::require_success(
                    &output,
                    "Android CLI failed to stop the emulator",
                ) {
                    let _ = events.send(Event::Warning {
                        message: error.to_string(),
                    });
                }
            }
            Err(error) if error.code == ErrorCode::Cancelled => return Err(error),
            Err(error) => {
                let _ = events.send(Event::Warning {
                    message: format!("Android CLI shutdown request failed: {error}"),
                });
            }
        }
    }
    Ok(())
}

async fn wait_then_force(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    serials: &[String],
    records: &[DiscoveryRecord],
    events: &mpsc::UnboundedSender<Event>,
    cancellation: &CancellationToken,
    timeouts: LifecycleTimeouts,
) -> Result<Vec<AvdId>, Error> {
    let pids = records.iter().map(|record| record.pid).collect::<Vec<_>>();
    send_started(
        events,
        "wait_stop",
        "wait for adb and emulator process exit",
    );
    if wait_stopped(
        backend,
        snapshot,
        serials,
        &pids,
        timeouts.stop,
        timeouts.adb_query,
        timeouts.poll,
        cancellation,
    )
    .await?
    {
        send_finished(events, "wait_stop", "emulator stopped");
        return Ok(Vec::new());
    }
    if records.is_empty() {
        return Err(Error::new(
            ErrorCode::Timeout,
            "emulator remained alive after graceful stop and has no known host process ID",
        ));
    }
    let _ = events.send(Event::Warning {
        message: "graceful stop timed out; forcing the emulator may damage snapshots".into(),
    });
    let mut forced_ids = Vec::new();
    signal_emulators(
        backend,
        records,
        platform::ProcessSignal::Terminate,
        &mut forced_ids,
    )?;
    if wait_stopped(
        backend,
        snapshot,
        serials,
        &pids,
        timeouts.signal,
        timeouts.adb_query,
        timeouts.poll,
        cancellation,
    )
    .await?
    {
        send_finished(events, "wait_stop", "emulator terminated");
        return Ok(unique_ids(forced_ids.iter()));
    }
    signal_emulators(
        backend,
        records,
        platform::ProcessSignal::Kill,
        &mut forced_ids,
    )?;
    if wait_stopped(
        backend,
        snapshot,
        serials,
        &pids,
        timeouts.signal,
        timeouts.adb_query,
        timeouts.poll,
        cancellation,
    )
    .await?
    {
        send_finished(events, "wait_stop", "emulator killed");
        Ok(unique_ids(forced_ids.iter()))
    } else {
        Err(Error::new(
            ErrorCode::Timeout,
            "emulator remained alive after forced stop",
        ))
    }
}

fn signal_emulators(
    backend: &dyn Backend,
    records: &[DiscoveryRecord],
    signal: platform::ProcessSignal,
    forced_ids: &mut Vec<AvdId>,
) -> Result<(), Error> {
    for record in records {
        if is_emulator_process(backend, record.pid)? {
            backend.signal(record.pid, signal)?;
            forced_ids.push(record.id.clone());
        }
    }
    Ok(())
}

/// Guards against PID reuse: a discovery file can outlive its emulator, and its
/// PID may later belong to an unrelated process.
fn is_emulator_process(backend: &dyn Backend, pid: u32) -> Result<bool, Error> {
    let Some(executable) = backend.process_executable(pid)? else {
        return Ok(false);
    };
    Ok(executable
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == model::TOOL_EMULATOR || name.starts_with("qemu-system-")))
}

#[allow(clippy::too_many_arguments)]
async fn wait_stopped(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    serials: &[String],
    pids: &[u32],
    timeout: Duration,
    adb_query: Duration,
    poll: Duration,
    cancellation: &CancellationToken,
) -> Result<bool, Error> {
    let deadline = Instant::now() + timeout;
    loop {
        if cancellation.is_cancelled() {
            return Err(Error::new(ErrorCode::Cancelled, "emulator stop cancelled"));
        }
        let mut processes_stopped = true;
        for pid in pids {
            if is_emulator_process(backend, *pid)? {
                processes_stopped = false;
                break;
            }
        }
        let serials_stopped = if serials.is_empty() {
            true
        } else {
            let devices = adb_devices(backend, snapshot, adb_query, cancellation).await?;
            serials
                .iter()
                .all(|serial| devices.iter().all(|device| &device.serial != serial))
        };
        if processes_stopped && serials_stopped {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        tokio::time::sleep(poll).await;
    }
}

async fn discovery_records(
    snapshot: &EnvironmentSnapshot,
    backend: &dyn Backend,
) -> Result<Vec<DiscoveryRecord>, Error> {
    let root = snapshot.paths.runtime_root.clone();
    let records = blocking(move || read_discovery_records(&root)).await?;
    let mut live = Vec::with_capacity(records.len());
    for record in records {
        if is_emulator_process(backend, record.pid)? {
            live.push(record);
        }
    }
    Ok(live)
}

fn read_discovery_records(root: &Path) -> Result<Vec<DiscoveryRecord>, Error> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(io_error(root, error)),
    };
    let mut records = Vec::new();
    for entry in entries {
        let path = entry.map_err(|error| io_error(root, error))?.path();
        let Some(pid) = path
            .file_stem()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix("pid_"))
            .and_then(|pid| pid.parse::<u32>().ok())
        else {
            continue;
        };
        let contents = match fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(io_error(&path, error)),
        };
        let document = avdfs::IniDocument::parse(&contents);
        let Some(id) = document
            .get("avd.id")
            .and_then(|value| AvdId::new(value.to_owned()).ok())
        else {
            continue;
        };
        let Some(serial) = document.get("port.serial").map(normalize_serial) else {
            continue;
        };
        let elapsed = fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok());
        records.push(DiscoveryRecord {
            id,
            serial,
            pid,
            elapsed,
        });
    }
    records.sort_by_key(|record| record.pid);
    Ok(records)
}

fn normalize_serial(value: &str) -> String {
    if value.starts_with("emulator-") {
        value.to_owned()
    } else {
        format!("emulator-{value}")
    }
}

struct LaunchFailureContext<'a> {
    id: &'a AvdId,
    args: &'a [String],
    emulator_path: &'a Path,
    avd_directory: &'a Path,
    configured_image: Option<&'a PackageId>,
    stdout_path: &'a Path,
    stderr_path: &'a Path,
    launched_pid: u32,
}

#[derive(Clone, Copy)]
enum StartupTermination {
    Exited(Option<i32>),
    DiscoveryTimedOut,
    AdbConnectTimedOut,
    BootTimedOut,
}

impl StartupTermination {
    fn allows_attribution(self, kind: drivers::emulator::LaunchFailureKind) -> bool {
        use drivers::emulator::LaunchFailureKind as Kind;
        match self {
            Self::Exited(_) | Self::DiscoveryTimedOut => true,
            Self::AdbConnectTimedOut => matches!(
                kind,
                Kind::AccelerationUnavailable
                    | Kind::GpuInitializationFailed
                    | Kind::InsufficientDiskSpace
            ),
            Self::BootTimedOut => {
                matches!(
                    kind,
                    Kind::GpuInitializationFailed | Kind::InsufficientDiskSpace
                )
            }
        }
    }
}

async fn classify_startup_failure(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    ctx: &LaunchFailureContext<'_>,
    termination: StartupTermination,
    adb_query: Duration,
    cancellation: &CancellationToken,
) -> Error {
    let stdout_path = ctx.stdout_path.to_path_buf();
    let stderr_path = ctx.stderr_path.to_path_buf();
    let (stdout, stderr) = blocking(move || {
        Ok((
            read_bounded_tail_bytes(&stdout_path, MIN_LOG_TAIL_BYTES).ok(),
            read_bounded_tail_bytes(&stderr_path, MIN_LOG_TAIL_BYTES).ok(),
        ))
    })
    .await
    .unwrap_or((None, None));

    let exit_status = match termination {
        StartupTermination::Exited(status) => status,
        StartupTermination::DiscoveryTimedOut
        | StartupTermination::AdbConnectTimedOut
        | StartupTermination::BootTimedOut => None,
    };
    let diagnostic = Some(Box::new(Diagnostic {
        command: Some(format!("emulator {}", ctx.args.join(" "))),
        stdout: stdout.clone(),
        stderr: stderr.clone(),
        exit_status,
    }));

    let matched = drivers::emulator::classify_launch_failure(
        stdout.as_deref().unwrap_or_default(),
        stderr.as_deref().unwrap_or_default(),
    )
    .filter(|matched| termination.allows_attribution(matched.kind));

    if let Some(matched) = matched {
        use drivers::emulator::LaunchFailureKind as Kind;
        let (code, message, reason) = match matched.kind {
            Kind::LockConflict => {
                if another_instance_is_live(
                    backend,
                    snapshot,
                    ctx.id,
                    ctx.launched_pid,
                    adb_query,
                    cancellation,
                )
                .await
                {
                    let msg = format!("Android virtual device {} is already running", ctx.id);
                    let reason = Reason::with_remedies(
                        ReasonCode::CapabilityUnavailable,
                        msg.clone(),
                        vec![Remedy::library_operation(
                            format!(
                                "stop the running emulator for {} or start with multi_instance enabled",
                                ctx.id
                            ),
                            None,
                            CapabilityId::RuntimeStop,
                        )],
                    );
                    (ErrorCode::DeviceRunning, msg, reason)
                } else {
                    let msg = format!(
                        "emulator for {} could not start because stale lock files remain in {}",
                        ctx.id,
                        ctx.avd_directory.display()
                    );
                    let quoted_dir =
                        ::environment::shell_quote(&ctx.avd_directory.to_string_lossy());
                    let reason = Reason::with_remedies(
                        ReasonCode::StaleLock,
                        msg.clone(),
                        vec![Remedy::manual(
                            format!(
                                "remove residual *.lock files under {}",
                                ctx.avd_directory.display()
                            ),
                            Some(format!("find {quoted_dir} -name '*.lock' -delete")),
                        )],
                    );
                    (ErrorCode::LaunchFailed, msg, reason)
                }
            }
            Kind::AccelerationUnavailable => {
                let msg = format!(
                    "emulator for {} failed to initialize hardware virtualization acceleration",
                    ctx.id
                );
                let reason = Reason::with_remedies(
                    ReasonCode::AccelerationUnavailable,
                    msg.clone(),
                    ::environment::runtime_acceleration_remedies(
                        &snapshot.host,
                        &matched.matched_line,
                    ),
                );
                (ErrorCode::LaunchFailed, msg, reason)
            }
            Kind::GpuInitializationFailed => {
                let msg = format!("emulator for {} failed to initialize GPU rendering", ctx.id);
                let quoted_emu = ::environment::shell_quote(&ctx.emulator_path.to_string_lossy());
                let quoted_id = ::environment::shell_quote(ctx.id.as_str());
                let reason = Reason::with_remedies(
                    ReasonCode::GpuInitializationFailed,
                    msg.clone(),
                    vec![
                        Remedy::library_operation(
                            "switch the AVD's GPU mode to software rendering (`swiftshader_indirect`) via `plan_edit`",
                            None,
                            CapabilityId::DevicesPlanEdit,
                        ),
                        Remedy::manual(
                            "launch the emulator with software GPU rendering",
                            Some(format!("{quoted_emu} -avd {quoted_id} -gpu swiftshader_indirect")),
                        ),
                    ],
                );
                (ErrorCode::LaunchFailed, msg, reason)
            }
            Kind::InvalidArguments => {
                let msg = format!(
                    "emulator for {} rejected invalid startup arguments ({})",
                    ctx.id, matched.matched_line
                );
                let reason = Reason::with_remedies(
                    ReasonCode::InvalidArguments,
                    msg.clone(),
                    vec![Remedy::manual(
                        "inspect emulator startup flags and AVD config.ini entries",
                        None,
                    )],
                );
                (ErrorCode::LaunchFailed, msg, reason)
            }
            Kind::InsufficientDiskSpace => {
                let msg = format!(
                    "emulator for {} failed due to insufficient free disk space",
                    ctx.id
                );
                let reason = Reason::with_remedies(
                    ReasonCode::InsufficientDiskSpace,
                    msg.clone(),
                    vec![Remedy::manual(
                        format!(
                            "free disk space on the filesystem hosting {} or remove unused snapshots and system images",
                            ctx.avd_directory.display()
                        ),
                        None,
                    )],
                );
                (ErrorCode::LaunchFailed, msg, reason)
            }
            Kind::BrokenSystemImage => {
                let msg = format!(
                    "emulator for {} could not locate a valid system image",
                    ctx.id
                );
                let remedies = if let Some(image) = ctx.configured_image {
                    vec![::environment::sdk_package_remedy(
                        &snapshot.paths.sdk_root,
                        &image.render_slash(),
                        &format!("system image {}", image.render_semicolon()),
                    )]
                } else {
                    vec![Remedy::manual(
                        "install the system image referenced by the AVD's config.ini",
                        None,
                    )]
                };
                let reason =
                    Reason::with_remedies(ReasonCode::CapabilityUnavailable, msg.clone(), remedies);
                (ErrorCode::LaunchFailed, msg, reason)
            }
        };
        let mut error = Error::new(code, message).with_reasons(vec![reason]);
        error.diagnostic = diagnostic;
        return error;
    }

    let mut error = match termination {
        StartupTermination::Exited(_) => Error::new(
            ErrorCode::LaunchFailed,
            format!("emulator for {} exited before Android was ready", ctx.id),
        ),
        StartupTermination::DiscoveryTimedOut => Error::new(
            ErrorCode::Timeout,
            "timed out waiting for emulator discovery",
        ),
        StartupTermination::AdbConnectTimedOut => Error::new(
            ErrorCode::Timeout,
            "timed out waiting for emulator adb connection",
        ),
        StartupTermination::BootTimedOut => {
            Error::new(ErrorCode::Timeout, "timed out waiting for Android to boot")
        }
    };
    error.diagnostic = diagnostic;
    error
}

async fn another_instance_is_live(
    backend: &dyn Backend,
    snapshot: &EnvironmentSnapshot,
    id: &AvdId,
    launched_pid: u32,
    adb_query: Duration,
    cancellation: &CancellationToken,
) -> bool {
    let Ok(probe) = probe_runtime(backend, snapshot, adb_query, cancellation).await else {
        return false;
    };
    let (instances, unattached) = probe.for_device(id);
    instances
        .iter()
        .any(|instance| instance.pid.as_value().copied() != Some(launched_pid))
        || unattached.iter().any(|record| record.pid != launched_pid)
}

fn read_emulator_logs(
    avd_root: &Path,
    user_root: &Path,
    logs_root: &Path,
    id: AvdId,
    max_lines: usize,
) -> Result<EmulatorLogs, Error> {
    let selected_dir = select_latest_log_directory(logs_root, id.as_str())?;
    let has_index = avdfs::AvdStore::new(avd_root, user_root).has_index(&id)?;
    if !has_index && selected_dir.is_none() {
        return Err(Error::new(
            ErrorCode::DeviceNotFound,
            format!("Android virtual device {id} was not found"),
        ));
    }

    let (stdout_path, stdout_tail) = match selected_dir
        .as_ref()
        .map(|dir| dir.join("stdout.log"))
        .filter(|path| path.is_file())
    {
        Some(path) => {
            let tail = read_log_tail(&path, max_lines)?;
            (Field::present(path), Field::present(tail))
        }
        None => (Field::Unavailable, Field::Unavailable),
    };

    let (stderr_path, stderr_tail) = match selected_dir
        .as_ref()
        .map(|dir| dir.join("stderr.log"))
        .filter(|path| path.is_file())
    {
        Some(path) => {
            let tail = read_log_tail(&path, max_lines)?;
            (Field::present(path), Field::present(tail))
        }
        None => (Field::Unavailable, Field::Unavailable),
    };

    Ok(EmulatorLogs {
        id,
        stdout_path,
        stderr_path,
        stdout_tail,
        stderr_tail,
    })
}

pub(crate) fn remove_device_logs(data_root: &Path, id: &AvdId) -> Result<(), Error> {
    avdfs::remove_path_if_present(&data_root.join("logs").join(id.as_str()))
}

fn select_latest_log_directory(logs_root: &Path, id: &str) -> Result<Option<PathBuf>, Error> {
    let device_logs_root = logs_root.join(id);
    let entries = match fs::read_dir(&device_logs_root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(&device_logs_root, error)),
    };
    let mut candidates = vec![device_logs_root.clone()];
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(io_error(&device_logs_root, error)),
        };
        let path = entry.path();
        if path.is_dir()
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix("port-"))
                .is_some_and(|port| !port.is_empty() && port.parse::<u16>().is_ok())
        {
            candidates.push(path);
        }
    }
    let mut best: Option<(Option<SystemTime>, PathBuf)> = None;
    for path in candidates {
        let log_modified = [path.join("stderr.log"), path.join("stdout.log")]
            .into_iter()
            .filter_map(|candidate| fs::metadata(candidate).and_then(|m| m.modified()).ok())
            .max();
        if log_modified.is_none() && path != device_logs_root {
            continue;
        }
        let replace = match &best {
            None => true,
            Some((best_time, best_path)) => {
                log_modified > *best_time || (log_modified == *best_time && path > *best_path)
            }
        };
        if replace {
            best = Some((log_modified, path));
        }
    }
    Ok(best.map(|(_, path)| path))
}

fn read_bounded_tail_bytes(path: &Path, max_bytes: u64) -> Result<String, Error> {
    let mut file = fs::File::open(path).map_err(|error| io_error(path, error))?;
    let len = file
        .metadata()
        .map_err(|error| io_error(path, error))?
        .len();
    let offset = len.saturating_sub(max_bytes);
    if offset > 0 {
        file.seek(SeekFrom::Start(offset))
            .map_err(|error| io_error(path, error))?;
    }
    let mut buffer = Vec::with_capacity((len - offset) as usize);
    file.read_to_end(&mut buffer)
        .map_err(|error| io_error(path, error))?;
    let slice = if offset > 0 {
        if let Some(newline_pos) = buffer.iter().position(|&b| b == b'\n') {
            &buffer[newline_pos + 1..]
        } else {
            let start = buffer
                .iter()
                .take(3)
                .take_while(|&&b| (b & 0b1100_0000) == 0b1000_0000)
                .count();
            &buffer[start..]
        }
    } else {
        &buffer[..]
    };
    Ok(String::from_utf8_lossy(slice).into_owned())
}

fn read_log_tail(path: &Path, max_lines: usize) -> Result<String, Error> {
    let max_bytes = (max_lines as u64)
        .saturating_mul(512)
        .clamp(MIN_LOG_TAIL_BYTES, MAX_LOG_TAIL_BYTES);
    let decoded = read_bounded_tail_bytes(path, max_bytes)?;
    let lines = decoded.lines().collect::<Vec<_>>();
    let start = lines.len().saturating_sub(max_lines);
    Ok(lines[start..].join("\n"))
}

fn io_error(path: &Path, error: std::io::Error) -> Error {
    Error::new(
        ErrorCode::Internal,
        format!(
            "runtime file operation failed for {}: {error}",
            path.display()
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{BoxFuture, ChildProcess};
    use model::{
        AndroidCliMetrics, CpuArchitecture, Host, Platform, PlatformPaths, ToolSource, ToolState,
        ToolStatus, ValueSource,
    };
    use process::CommandSpec;
    use std::{
        path::PathBuf,
        sync::{
            atomic::{AtomicU64, Ordering},
            Mutex,
        },
    };

    static NEXT_ROOT: AtomicU64 = AtomicU64::new(1);
    const UNRELATED_PID: u32 = 7777;

    #[derive(Default)]
    struct FakeState {
        alive: bool,
        serial_visible: bool,
        extra_serials: Vec<String>,
        ready: bool,
        exit_immediately: bool,
        require_kill: bool,
        spawn_count: usize,
        spawned_args: Vec<Vec<String>>,
        signals: Vec<platform::ProcessSignal>,
    }

    struct FakeBackend {
        root: PathBuf,
        id: AvdId,
        pid: u32,
        state: Arc<Mutex<FakeState>>,
    }

    struct FakeChild {
        pid: u32,
        state: Arc<Mutex<FakeState>>,
    }

    impl ChildProcess for FakeChild {
        fn id(&self) -> u32 {
            self.pid
        }

        fn try_exit(&mut self) -> Result<Option<Option<i32>>, Error> {
            let state = self.state.lock().unwrap();
            Ok(state.exit_immediately.then_some(Some(1)))
        }
    }

    impl Backend for FakeBackend {
        fn execute<'a>(
            &'a self,
            invocation: drivers::Invocation,
            cancellation: &'a CancellationToken,
            _timeout: Duration,
        ) -> BoxFuture<'a, Result<process::Output, Error>> {
            Box::pin(async move {
                if cancellation.is_cancelled() {
                    return Err(Error::new(ErrorCode::Cancelled, "cancelled"));
                }
                let args = invocation.args;
                let mut state = self.state.lock().unwrap();
                if args == ["devices", "-l"] {
                    let mut lines = String::from("List of devices attached\n");
                    if state.serial_visible {
                        lines.push_str("emulator-5554 device transport_id:1\n");
                    }
                    for serial in &state.extra_serials {
                        lines.push_str(&format!("{serial} device transport_id:2\n"));
                    }
                    return Ok(output(lines));
                }
                if args.ends_with(&[
                    "shell".into(),
                    "getprop".into(),
                    "ro.boot.qemu.avd_name".into(),
                ]) {
                    return Ok(output(format!("{}\n", self.id)));
                }
                if args.ends_with(&[
                    "shell".into(),
                    "getprop".into(),
                    "sys.boot_completed".into(),
                ]) {
                    return Ok(output(if state.ready { "1\n" } else { "\n" }));
                }
                if args.ends_with(&["shell".into(), "pm".into(), "path".into(), "android".into()]) {
                    return Ok(output(if state.ready {
                        "package:/system/framework/framework-res.apk\n"
                    } else {
                        "\n"
                    }));
                }
                if args.ends_with(&["emu".into(), "kill".into()]) {
                    if !state.require_kill {
                        state.alive = false;
                        state.serial_visible = false;
                        state.extra_serials.clear();
                    }
                    return Ok(output("OK: killing emulator, bye bye\n"));
                }
                if args.iter().any(|argument| argument == "stop") {
                    state.alive = false;
                    state.serial_visible = false;
                    state.extra_serials.clear();
                    return Ok(output("stopped\n"));
                }
                Ok(output(""))
            })
        }

        fn spawn_detached(
            &self,
            spec: CommandSpec,
            stdout_path: &Path,
            stderr_path: &Path,
            _cancellation: &CancellationToken,
        ) -> Result<Box<dyn ChildProcess>, Error> {
            fs::write(stdout_path, "emulator stdout\n").unwrap();
            fs::write(stderr_path, "emulator stderr\n").unwrap();
            fs::create_dir_all(&self.root).unwrap();
            let port = spec
                .args
                .windows(2)
                .find_map(|pair| (pair[0] == "-port").then(|| pair[1].as_str()))
                .unwrap_or("5554")
                .to_owned();
            let mut state = self.state.lock().unwrap();
            let pid = self.pid + state.spawn_count as u32;
            fs::write(
                self.root.join(format!("pid_{pid}.ini")),
                format!("avd.id={}\nport.serial={port}\n", self.id),
            )
            .unwrap();
            state.spawn_count += 1;
            state.spawned_args.push(spec.args);
            state.alive = !state.exit_immediately;
            if !state.exit_immediately {
                if port == "5554" {
                    state.serial_visible = true;
                } else {
                    state.extra_serials.push(format!("emulator-{port}"));
                }
            }
            Ok(Box::new(FakeChild {
                pid,
                state: Arc::clone(&self.state),
            }))
        }

        fn process_executable(&self, pid: u32) -> Result<Option<PathBuf>, Error> {
            let state = self.state.lock().unwrap();
            let in_spawn_range =
                pid >= self.pid && pid <= self.pid + state.spawn_count.saturating_sub(1) as u32;
            Ok(if (pid == self.pid || in_spawn_range) && state.alive {
                Some(PathBuf::from(
                    "/sdk/emulator/qemu/darwin-aarch64/qemu-system-aarch64",
                ))
            } else if pid == UNRELATED_PID {
                Some(PathBuf::from("/usr/bin/unrelated"))
            } else {
                None
            })
        }

        fn signal(&self, pid: u32, signal: platform::ProcessSignal) -> Result<(), Error> {
            let mut state = self.state.lock().unwrap();
            let in_spawn_range =
                pid >= self.pid && pid <= self.pid + state.spawn_count.saturating_sub(1) as u32;
            assert!(
                pid == self.pid || in_spawn_range,
                "unexpected signal to pid {pid}"
            );
            state.signals.push(signal);
            if signal == platform::ProcessSignal::Kill || !state.require_kill {
                state.alive = false;
                state.serial_visible = false;
                state.extra_serials.clear();
            }
            Ok(())
        }
    }

    fn output(stdout: impl Into<String>) -> process::Output {
        process::Output {
            status: Some(0),
            stdout: stdout.into(),
            stderr: String::new(),
        }
    }

    fn temp_root(suffix: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "{}runtime_{}_{}_{suffix}",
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
            acceleration: model::AccelerationStatus::available(model::AccelerationBackend::Hvf),
            paths: PlatformPaths {
                sdk_root: root.join("sdk"),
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
            installed_packages: Vec::new(),
            incomplete_plans: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    fn configured_avd(snapshot: &EnvironmentSnapshot, id: &AvdId) {
        let directory = snapshot.paths.avd_root.join(format!("{id}.avd"));
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            snapshot.paths.avd_root.join(format!("{id}.ini")),
            format!("path={}\ntarget=android-36\n", directory.display()),
        )
        .unwrap();
        fs::write(directory.join("config.ini"), "target=android-36\n").unwrap();
    }

    fn backend(root: &Path, id: &AvdId, state: FakeState) -> Arc<FakeBackend> {
        Arc::new(FakeBackend {
            root: root.join("runtime"),
            id: id.clone(),
            pid: 4242,
            state: Arc::new(Mutex::new(state)),
        })
    }

    fn fast_timeouts() -> LifecycleTimeouts {
        LifecycleTimeouts {
            adb_query: Duration::from_millis(20),
            discovery: Duration::from_millis(20),
            adb_connect: Duration::from_millis(20),
            boot: Duration::from_millis(20),
            stop: Duration::from_millis(1),
            signal: Duration::from_millis(1),
            poll: Duration::from_millis(1),
        }
    }

    #[tokio::test]
    async fn discovery_prefers_a_live_discovery_file() {
        let root = temp_root("discover");
        let id = test_id("discover");
        let snapshot = snapshot(&root);
        fs::create_dir_all(&snapshot.paths.runtime_root).unwrap();
        fs::write(
            snapshot.paths.runtime_root.join("pid_4242.ini"),
            format!("avd.id={id}\nport.serial=5554\n"),
        )
        .unwrap();
        let backend = backend(
            &root,
            &id,
            FakeState {
                alive: true,
                serial_visible: true,
                ..FakeState::default()
            },
        );
        let instances = discover(
            backend.as_ref(),
            &snapshot,
            ADB_QUERY_TIMEOUT,
            &CancellationToken::new(),
        )
        .await
        .unwrap();

        assert_eq!(instances.len(), 1);
        assert_eq!(instances[0].id, id);
        assert_eq!(instances[0].pid.as_value(), Some(&4242));
        let _ = fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn discovery_falls_back_to_the_boot_property() {
        let root = temp_root("property-fallback");
        let id = test_id("property_fallback");
        let snapshot = snapshot(&root);
        let backend = backend(
            &root,
            &id,
            FakeState {
                serial_visible: true,
                ..FakeState::default()
            },
        );
        let instances = discover(
            backend.as_ref(),
            &snapshot,
            ADB_QUERY_TIMEOUT,
            &CancellationToken::new(),
        )
        .await
        .unwrap();

        assert_eq!(instances.len(), 1);
        assert_eq!(instances[0].id, id);
        assert!(instances[0].pid.as_value().is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn starts_detached_and_waits_for_both_boot_conditions() {
        let root = temp_root("start");
        let id = test_id("start");
        let snapshot = snapshot(&root);
        configured_avd(&snapshot, &id);
        let backend = backend(
            &root,
            &id,
            FakeState {
                ready: true,
                ..FakeState::default()
            },
        );
        let (events, mut receiver) = mpsc::unbounded_channel();
        let result = start_with_backend(
            id.clone(),
            StartOptions::default(),
            snapshot,
            events,
            CancellationToken::new(),
            backend.clone(),
            fast_timeouts(),
        )
        .await
        .unwrap();

        assert!(matches!(result, OperationResult::DeviceStarted { .. }));
        assert_eq!(backend.state.lock().unwrap().spawn_count, 1);
        let collected = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
        assert!(collected.iter().any(|event| {
            matches!(event, Event::StepFinished { step, .. } if step == "wait_boot")
        }));
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn early_process_exit_maps_to_launch_failed_with_logs() {
        let root = temp_root("launch-failed");
        let id = test_id("launch_failed");
        let snapshot = snapshot(&root);
        configured_avd(&snapshot, &id);
        let backend = backend(
            &root,
            &id,
            FakeState {
                exit_immediately: true,
                ..FakeState::default()
            },
        );
        let (events, _receiver) = mpsc::unbounded_channel();
        let error = start_with_backend(
            id,
            StartOptions::default(),
            snapshot,
            events,
            CancellationToken::new(),
            backend,
            fast_timeouts(),
        )
        .await
        .unwrap_err();

        assert_eq!(error.code, ErrorCode::LaunchFailed);
        assert_eq!(
            error
                .diagnostic
                .as_ref()
                .and_then(|diagnostic| diagnostic.exit_status),
            Some(1)
        );
        assert!(error
            .diagnostic
            .as_ref()
            .and_then(|diagnostic| diagnostic.stderr.as_deref())
            .unwrap()
            .contains("emulator stderr"));
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn cancelling_start_kills_the_detached_process() {
        let root = temp_root("cancel-start");
        let id = test_id("cancel_start");
        let snapshot = snapshot(&root);
        configured_avd(&snapshot, &id);
        let backend = backend(&root, &id, FakeState::default());
        let cancellation = CancellationToken::new();
        let cancellation_for_task = cancellation.clone();
        let backend_for_task = backend.clone();
        let (events, _receiver) = mpsc::unbounded_channel();
        let task = tokio::spawn(async move {
            start_with_backend(
                id,
                StartOptions::default(),
                snapshot,
                events,
                cancellation_for_task,
                backend_for_task,
                fast_timeouts(),
            )
            .await
        });
        loop {
            if backend.state.lock().unwrap().spawn_count == 1 {
                break;
            }
            tokio::task::yield_now().await;
        }
        cancellation.cancel();
        let error = task.await.unwrap().unwrap_err();

        assert_eq!(error.code, ErrorCode::Cancelled);
        assert_eq!(
            backend.state.lock().unwrap().signals,
            [platform::ProcessSignal::Kill]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn stop_escalates_to_kill_warns_and_invalidates_quick_boot_snapshot() {
        let root = temp_root("stop");
        let id = test_id("stop");
        let snapshot = snapshot(&root);
        configured_avd(&snapshot, &id);
        let default_boot = snapshot
            .paths
            .avd_root
            .join(format!("{id}.avd/snapshots/default_boot"));
        fs::create_dir_all(&default_boot).unwrap();
        fs::write(default_boot.join("snapshot.pb"), "state").unwrap();
        fs::create_dir_all(&snapshot.paths.runtime_root).unwrap();
        fs::write(
            snapshot.paths.runtime_root.join("pid_4242.ini"),
            format!("avd.id={id}\nport.serial=5554\n"),
        )
        .unwrap();
        let backend = backend(
            &root,
            &id,
            FakeState {
                alive: true,
                serial_visible: true,
                require_kill: true,
                ..FakeState::default()
            },
        );
        let (events, mut receiver) = mpsc::unbounded_channel();
        let stopped = stop_matching(
            Some(&id),
            &snapshot,
            StopStrategy {
                use_adb: true,
                metrics: AndroidCliMetrics::Inherit,
            },
            &events,
            &CancellationToken::new(),
            backend.as_ref(),
            fast_timeouts(),
        )
        .await
        .unwrap();

        assert_eq!(stopped, vec![id]);
        assert!(!default_boot.exists());
        assert_eq!(
            backend.state.lock().unwrap().signals,
            [
                platform::ProcessSignal::Terminate,
                platform::ProcessSignal::Kill
            ]
        );
        assert!(std::iter::from_fn(|| receiver.try_recv().ok())
            .any(|event| matches!(event, Event::Warning { .. })));
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn stop_uses_android_cli_when_adb_is_not_selected() {
        let root = temp_root("stop-fallback");
        let id = test_id("stop_fallback");
        let snapshot = snapshot(&root);
        fs::create_dir_all(&snapshot.paths.runtime_root).unwrap();
        fs::write(
            snapshot.paths.runtime_root.join("pid_4242.ini"),
            format!("avd.id={id}\nport.serial=5554\n"),
        )
        .unwrap();
        let backend = backend(
            &root,
            &id,
            FakeState {
                alive: true,
                ..FakeState::default()
            },
        );
        let (events, _receiver) = mpsc::unbounded_channel();
        let stopped = stop_matching(
            Some(&id),
            &snapshot,
            StopStrategy {
                use_adb: false,
                metrics: AndroidCliMetrics::Inherit,
            },
            &events,
            &CancellationToken::new(),
            backend.as_ref(),
            fast_timeouts(),
        )
        .await
        .unwrap();

        assert_eq!(stopped, vec![id]);
        assert!(backend.state.lock().unwrap().signals.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn stale_discovery_file_with_a_reused_pid_is_never_signalled() {
        let root = temp_root("reused-pid");
        let id = test_id("reused_pid");
        let snapshot = snapshot(&root);
        fs::create_dir_all(&snapshot.paths.runtime_root).unwrap();
        fs::write(
            snapshot
                .paths
                .runtime_root
                .join(format!("pid_{UNRELATED_PID}.ini")),
            format!("avd.id={id}\nport.serial=5554\n"),
        )
        .unwrap();
        let backend = backend(&root, &id, FakeState::default());

        let instances = discover(
            backend.as_ref(),
            &snapshot,
            ADB_QUERY_TIMEOUT,
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert!(instances.is_empty());

        let (events, _receiver) = mpsc::unbounded_channel();
        let stopped = stop_matching(
            Some(&id),
            &snapshot,
            StopStrategy {
                use_adb: true,
                metrics: AndroidCliMetrics::Inherit,
            },
            &events,
            &CancellationToken::new(),
            backend.as_ref(),
            fast_timeouts(),
        )
        .await
        .unwrap();

        assert!(stopped.is_empty());
        assert!(backend.state.lock().unwrap().signals.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn starting_a_running_instance_waits_for_readiness_without_relaunching() {
        let root = temp_root("already-running");
        let id = test_id("already_running");
        let snapshot = snapshot(&root);
        fs::create_dir_all(&snapshot.paths.runtime_root).unwrap();
        fs::write(
            snapshot.paths.runtime_root.join("pid_4242.ini"),
            format!("avd.id={id}\nport.serial=5554\n"),
        )
        .unwrap();
        let booting = backend(
            &root,
            &id,
            FakeState {
                alive: true,
                serial_visible: true,
                ..FakeState::default()
            },
        );
        let (events, _receiver) = mpsc::unbounded_channel();
        let error = start_with_backend(
            id.clone(),
            StartOptions::default(),
            snapshot.clone(),
            events,
            CancellationToken::new(),
            booting.clone(),
            fast_timeouts(),
        )
        .await
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::Timeout);
        assert_eq!(booting.state.lock().unwrap().spawn_count, 0);

        booting.state.lock().unwrap().ready = true;
        let (events, _receiver) = mpsc::unbounded_channel();
        let result = start_with_backend(
            id,
            StartOptions::default(),
            snapshot,
            events,
            CancellationToken::new(),
            booting.clone(),
            fast_timeouts(),
        )
        .await
        .unwrap();
        assert!(matches!(result, OperationResult::DeviceStarted { .. }));
        assert_eq!(booting.state.lock().unwrap().spawn_count, 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn custom_start_options_reject_already_running_instance_without_multi_instance() {
        let root = temp_root("custom-running-rejected");
        let id = test_id("custom_running");
        let snapshot = snapshot(&root);
        fs::create_dir_all(&snapshot.paths.runtime_root).unwrap();
        fs::write(
            snapshot.paths.runtime_root.join("pid_4242.ini"),
            format!("avd.id={id}\nport.serial=5554\n"),
        )
        .unwrap();
        let running = backend(
            &root,
            &id,
            FakeState {
                alive: true,
                serial_visible: true,
                ready: true,
                ..FakeState::default()
            },
        );
        let (events, _receiver) = mpsc::unbounded_channel();
        let error = start_with_backend(
            id,
            StartOptions {
                cold: true,
                ..StartOptions::default()
            },
            snapshot,
            events,
            CancellationToken::new(),
            running.clone(),
            fast_timeouts(),
        )
        .await
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::DeviceRunning);
        assert_eq!(running.state.lock().unwrap().spawn_count, 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn start_with_multi_instance_and_custom_flags_allocates_next_free_port() {
        let root = temp_root("multi-instance");
        let id = test_id("multi_instance");
        let snapshot = snapshot(&root);
        configured_avd(&snapshot, &id);
        let ci_ready_dir = snapshot
            .paths
            .avd_root
            .join(format!("{id}.avd/snapshots/ci_ready"));
        fs::create_dir_all(&ci_ready_dir).unwrap();
        fs::write(ci_ready_dir.join("snapshot.pb"), "manifest").unwrap();
        fs::create_dir_all(
            snapshot
                .paths
                .avd_root
                .join(format!("{id}.avd/snapshots/empty_incomplete")),
        )
        .unwrap();
        fs::create_dir_all(&snapshot.paths.runtime_root).unwrap();
        fs::write(
            snapshot.paths.runtime_root.join("pid_4242.ini"),
            format!("avd.id={id}\nport.serial=5554\n"),
        )
        .unwrap();
        let backend = backend(
            &root,
            &id,
            FakeState {
                alive: true,
                serial_visible: true,
                ready: true,
                spawn_count: 1,
                ..FakeState::default()
            },
        );

        let (events, _receiver) = mpsc::unbounded_channel();
        let missing_snapshot_err = start_with_backend(
            id.clone(),
            StartOptions {
                snapshot: Some(model::SnapshotId::new("empty_incomplete").unwrap()),
                multi_instance: true,
                ..StartOptions::default()
            },
            snapshot.clone(),
            events,
            CancellationToken::new(),
            backend.clone(),
            fast_timeouts(),
        )
        .await
        .unwrap_err();
        assert_eq!(missing_snapshot_err.code, ErrorCode::PreconditionFailed);
        assert_eq!(backend.state.lock().unwrap().spawn_count, 1);

        let (events, _receiver) = mpsc::unbounded_channel();
        let result = start_with_backend(
            id.clone(),
            StartOptions {
                cold: false,
                no_snapshot_save: true,
                snapshot: Some(model::SnapshotId::new("ci_ready").unwrap()),
                wipe_data: false,
                headless: true,
                multi_instance: true,
            },
            snapshot.clone(),
            events,
            CancellationToken::new(),
            backend.clone(),
            fast_timeouts(),
        )
        .await
        .unwrap();

        let OperationResult::DeviceStarted { instance } = result else {
            panic!("expected DeviceStarted");
        };
        assert_eq!(instance.id, id);
        let started_serial = instance.serial.as_value().unwrap().as_str();
        assert_ne!(started_serial, "emulator-5554");
        let state = backend.state.lock().unwrap();
        assert_eq!(state.spawn_count, 2);
        let args = &state.spawned_args[0];
        assert!(args.contains(&"-snapshot".to_owned()));
        assert!(args.contains(&"ci_ready".to_owned()));
        assert!(args.contains(&"-no-snapshot-save".to_owned()));
        assert!(!args.contains(&"-wipe-data".to_owned()));
        assert!(args.contains(&"-no-window".to_owned()));
        assert!(args.contains(&"-read-only".to_owned()));
        assert!(args.contains(&"-port".to_owned()));
        drop(state);
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn boot_status_detects_stuck_instance_past_boot_timeout() {
        let root = temp_root("boot-stuck");
        let id = test_id("boot_stuck");
        let snapshot = snapshot(&root);
        fs::create_dir_all(&snapshot.paths.runtime_root).unwrap();
        let discovery_path = snapshot.paths.runtime_root.join("pid_4242.ini");
        fs::write(&discovery_path, format!("avd.id={id}\nport.serial=5554\n")).unwrap();
        let backend = backend(
            &root,
            &id,
            FakeState {
                alive: true,
                serial_visible: true,
                ready: false,
                ..FakeState::default()
            },
        );

        let booting_status = boot_status_with_backend(
            backend.as_ref(),
            &snapshot,
            &id,
            &CancellationToken::new(),
            PRESET_TIMEOUTS,
        )
        .await
        .unwrap();
        assert_eq!(booting_status, BootStatus::Booting);

        let ten_minutes_ago = std::time::SystemTime::now() - Duration::from_secs(600);
        fs::File::options()
            .write(true)
            .open(&discovery_path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(ten_minutes_ago))
            .unwrap();

        let stuck_status = boot_status_with_backend(
            backend.as_ref(),
            &snapshot,
            &id,
            &CancellationToken::new(),
            PRESET_TIMEOUTS,
        )
        .await
        .unwrap();
        assert_eq!(stuck_status, BootStatus::Stuck);
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn pre_adb_discovery_file_counts_as_running_and_port_reservations_do_not_collide() {
        let root = temp_root("pre-adb");
        let id = test_id("pre_adb");
        let snapshot = snapshot(&root);
        fs::create_dir_all(&snapshot.paths.runtime_root).unwrap();
        fs::write(
            snapshot.paths.runtime_root.join("pid_4242.ini"),
            format!("avd.id={id}\nport.serial=5554\n"),
        )
        .unwrap();
        let backend = backend(
            &root,
            &id,
            FakeState {
                alive: true,
                serial_visible: false,
                ..FakeState::default()
            },
        );

        assert!(is_running(
            backend.as_ref(),
            &snapshot,
            &id,
            ADB_QUERY_TIMEOUT,
            &CancellationToken::new(),
        )
        .await
        .unwrap());
        let (events, _receiver) = mpsc::unbounded_channel();
        let error = start_with_backend(
            id,
            StartOptions {
                cold: true,
                ..StartOptions::default()
            },
            snapshot.clone(),
            events,
            CancellationToken::new(),
            backend.clone(),
            fast_timeouts(),
        )
        .await
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::DeviceRunning);

        let port_one = allocate_console_port(
            backend.as_ref(),
            &snapshot,
            ADB_QUERY_TIMEOUT,
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        let port_two = allocate_console_port(
            backend.as_ref(),
            &snapshot,
            ADB_QUERY_TIMEOUT,
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_ne!(port_one.0, 5554);
        assert_ne!(port_two.0, 5554);
        assert_ne!(port_one.0, port_two.0);
        drop(port_one);
        drop(port_two);
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn stop_all_stops_all_running_instances_and_is_idempotent_when_empty() {
        let root = temp_root("stop-all");
        let id = test_id("stop_all");
        let snapshot = snapshot(&root);
        fs::create_dir_all(&snapshot.paths.runtime_root).unwrap();
        fs::write(
            snapshot.paths.runtime_root.join("pid_4242.ini"),
            format!("avd.id={id}\nport.serial=5554\n"),
        )
        .unwrap();
        let backend = backend(
            &root,
            &id,
            FakeState {
                alive: true,
                serial_visible: true,
                ..FakeState::default()
            },
        );
        let (events, _receiver) = mpsc::unbounded_channel();
        let stopped = stop_matching(
            None,
            &snapshot,
            StopStrategy {
                use_adb: true,
                metrics: AndroidCliMetrics::Inherit,
            },
            &events,
            &CancellationToken::new(),
            backend.as_ref(),
            fast_timeouts(),
        )
        .await
        .unwrap();
        assert_eq!(stopped, vec![id]);

        let (events, _receiver) = mpsc::unbounded_channel();
        let empty = stop_matching(
            None,
            &snapshot,
            StopStrategy {
                use_adb: true,
                metrics: AndroidCliMetrics::Inherit,
            },
            &events,
            &CancellationToken::new(),
            backend.as_ref(),
            fast_timeouts(),
        )
        .await
        .unwrap();
        assert!(empty.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn stop_all_only_invalidates_quick_boot_for_forced_instances() {
        struct MixedStopBackend {
            hung_pid: u32,
            graceful_alive: Mutex<bool>,
            hung_alive: Mutex<bool>,
        }

        impl Backend for MixedStopBackend {
            fn execute<'a>(
                &'a self,
                invocation: drivers::Invocation,
                _cancellation: &'a CancellationToken,
                _timeout: Duration,
            ) -> BoxFuture<'a, Result<process::Output, Error>> {
                Box::pin(async move {
                    let args = invocation.args;
                    if args == ["devices", "-l"] {
                        let mut out = String::from("List of devices attached\n");
                        if *self.graceful_alive.lock().unwrap() {
                            out.push_str("emulator-5554 device transport_id:1\n");
                        }
                        if *self.hung_alive.lock().unwrap() {
                            out.push_str("emulator-5556 device transport_id:2\n");
                        }
                        return Ok(output(out));
                    }
                    if args == ["-s", "emulator-5554", "emu", "kill"] {
                        *self.graceful_alive.lock().unwrap() = false;
                        return Ok(output("OK\n"));
                    }
                    if args == ["-s", "emulator-5556", "emu", "kill"] {
                        return Ok(output("OK\n"));
                    }
                    Ok(output(""))
                })
            }

            fn spawn_detached(
                &self,
                _spec: CommandSpec,
                _stdout_path: &Path,
                _stderr_path: &Path,
                _cancellation: &CancellationToken,
            ) -> Result<Box<dyn ChildProcess>, Error> {
                unreachable!()
            }

            fn process_executable(&self, pid: u32) -> Result<Option<PathBuf>, Error> {
                let alive = if pid == self.hung_pid {
                    *self.hung_alive.lock().unwrap()
                } else {
                    *self.graceful_alive.lock().unwrap()
                };
                Ok(alive.then(|| {
                    PathBuf::from("/sdk/emulator/qemu/darwin-aarch64/qemu-system-aarch64")
                }))
            }

            fn signal(&self, pid: u32, _signal: platform::ProcessSignal) -> Result<(), Error> {
                assert_eq!(
                    pid, self.hung_pid,
                    "graceful instance must not be signalled"
                );
                *self.hung_alive.lock().unwrap() = false;
                Ok(())
            }
        }

        let root = temp_root("stop-all-selective");
        let graceful_id = test_id("graceful");
        let hung_id = test_id("hung");
        let snapshot = snapshot(&root);
        configured_avd(&snapshot, &graceful_id);
        configured_avd(&snapshot, &hung_id);
        let graceful_snap = snapshot
            .paths
            .avd_root
            .join(format!("{graceful_id}.avd/snapshots/default_boot"));
        let hung_snap = snapshot
            .paths
            .avd_root
            .join(format!("{hung_id}.avd/snapshots/default_boot"));
        fs::create_dir_all(&graceful_snap).unwrap();
        fs::create_dir_all(&hung_snap).unwrap();
        fs::create_dir_all(&snapshot.paths.runtime_root).unwrap();
        fs::write(
            snapshot.paths.runtime_root.join("pid_6001.ini"),
            format!("avd.id={graceful_id}\nport.serial=5554\n"),
        )
        .unwrap();
        fs::write(
            snapshot.paths.runtime_root.join("pid_6002.ini"),
            format!("avd.id={hung_id}\nport.serial=5556\n"),
        )
        .unwrap();

        let backend = MixedStopBackend {
            hung_pid: 6002,
            graceful_alive: Mutex::new(true),
            hung_alive: Mutex::new(true),
        };
        let (events, _rx) = mpsc::unbounded_channel();
        let stopped = stop_matching(
            None,
            &snapshot,
            StopStrategy {
                use_adb: true,
                metrics: AndroidCliMetrics::Inherit,
            },
            &events,
            &CancellationToken::new(),
            &backend,
            fast_timeouts(),
        )
        .await
        .unwrap();

        assert_eq!(stopped, vec![graceful_id, hung_id]);
        assert!(graceful_snap.is_dir());
        assert!(!hung_snap.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn attributes_emulator_launch_failures_and_reads_bounded_logs() {
        struct CustomStderrBackend {
            stderr_text: String,
            exit_immediately: bool,
            other_live_pid: Option<u32>,
        }

        struct CustomChild {
            exit_immediately: bool,
        }

        impl ChildProcess for CustomChild {
            fn id(&self) -> u32 {
                9001
            }

            fn try_exit(&mut self) -> Result<Option<Option<i32>>, Error> {
                Ok(self.exit_immediately.then_some(Some(1)))
            }
        }

        impl Backend for CustomStderrBackend {
            fn execute<'a>(
                &'a self,
                invocation: drivers::Invocation,
                _cancellation: &'a CancellationToken,
                _timeout: Duration,
            ) -> BoxFuture<'a, Result<process::Output, Error>> {
                Box::pin(async move {
                    if invocation.args == ["devices", "-l"] {
                        return Ok(output("List of devices attached\n"));
                    }
                    Ok(output(""))
                })
            }

            fn spawn_detached(
                &self,
                _spec: CommandSpec,
                stdout_path: &Path,
                stderr_path: &Path,
                _cancellation: &CancellationToken,
            ) -> Result<Box<dyn ChildProcess>, Error> {
                fs::write(stdout_path, "line1\nline2\nline3\n").unwrap();
                fs::write(stderr_path, &self.stderr_text).unwrap();
                Ok(Box::new(CustomChild {
                    exit_immediately: self.exit_immediately,
                }))
            }

            fn process_executable(&self, pid: u32) -> Result<Option<PathBuf>, Error> {
                Ok((Some(pid) == self.other_live_pid).then(|| {
                    PathBuf::from("/sdk/emulator/qemu/darwin-aarch64/qemu-system-aarch64")
                }))
            }

            fn signal(&self, _pid: u32, _signal: platform::ProcessSignal) -> Result<(), Error> {
                Ok(())
            }
        }

        let root = temp_root("launch-attribution");
        let id = test_id("attr");
        let mut snap = snapshot(&root);
        snap.host.platform = Platform::Linux;
        configured_avd(&snap, &id);
        fs::write(
            snap.paths.avd_root.join(format!("{id}.avd/config.ini")),
            "target=android-36\nimage.sysdir.1=system-images/android-36/google_apis/arm64-v8a/\n",
        )
        .unwrap();

        // Before launch, logs are unavailable; missing device returns DeviceNotFound
        let missing_logs = emulator_logs(&snap, &test_id("nonexistent"), None)
            .await
            .unwrap_err();
        assert_eq!(missing_logs.code, ErrorCode::DeviceNotFound);
        assert_eq!(
            emulator_logs(&snap, &id, Some(0)).await.unwrap_err().code,
            ErrorCode::InvalidInput
        );
        let initial_logs = emulator_logs(&snap, &id, None).await.unwrap();
        assert!(initial_logs.stdout_path.as_value().is_none());
        assert!(initial_logs.stderr_tail.as_value().is_none());

        // 1. Stale lock conflict (no live process)
        let stale_err = start_with_backend(
            id.clone(),
            StartOptions::default(),
            snap.clone(),
            mpsc::unbounded_channel().0,
            CancellationToken::new(),
            Arc::new(CustomStderrBackend {
                stderr_text: "ERROR   | Running multiple emulators with the same AVD\n".into(),
                exit_immediately: true,
                other_live_pid: None,
            }),
            fast_timeouts(),
        )
        .await
        .unwrap_err();
        assert_eq!(stale_err.code, ErrorCode::LaunchFailed);
        assert_eq!(stale_err.reasons[0].code, ReasonCode::StaleLock);
        assert!(stale_err.reasons[0].remedies[0]
            .command
            .as_deref()
            .unwrap()
            .contains("-name '*.lock' -delete"));

        // 2. GPU failure while hung (classified even when hitting discovery timeout!)
        let gpu_err = start_with_backend(
            id.clone(),
            StartOptions::default(),
            snap.clone(),
            mpsc::unbounded_channel().0,
            CancellationToken::new(),
            Arc::new(CustomStderrBackend {
                stderr_text: "ERROR   | Failed to initialize backend EGL display\n".into(),
                exit_immediately: false,
                other_live_pid: None,
            }),
            fast_timeouts(),
        )
        .await
        .unwrap_err();
        assert_eq!(gpu_err.code, ErrorCode::LaunchFailed);
        assert_eq!(gpu_err.reasons[0].code, ReasonCode::GpuInitializationFailed);
        assert_eq!(
            gpu_err.reasons[0].remedies[0].operation,
            Some(CapabilityId::DevicesPlanEdit)
        );

        // 3. KVM permission denied at runtime
        let kvm_err = start_with_backend(
            id.clone(),
            StartOptions::default(),
            snap.clone(),
            mpsc::unbounded_channel().0,
            CancellationToken::new(),
            Arc::new(CustomStderrBackend {
                stderr_text: "qemu-system-aarch64: /dev/kvm: Permission denied\n".into(),
                exit_immediately: true,
                other_live_pid: None,
            }),
            fast_timeouts(),
        )
        .await
        .unwrap_err();
        assert_eq!(kvm_err.code, ErrorCode::LaunchFailed);
        assert_eq!(kvm_err.reasons[0].code, ReasonCode::AccelerationUnavailable);
        assert!(kvm_err.reasons[0].remedies[0]
            .command
            .as_deref()
            .unwrap()
            .contains("usermod -aG kvm"));

        // 4. Broken system image suggests PackagesInstall remedy
        let img_err = start_with_backend(
            id.clone(),
            StartOptions::default(),
            snap.clone(),
            mpsc::unbounded_channel().0,
            CancellationToken::new(),
            Arc::new(CustomStderrBackend {
                stderr_text: "PANIC: Broken AVD system path. Check your ANDROID_SDK_ROOT\n".into(),
                exit_immediately: true,
                other_live_pid: None,
            }),
            fast_timeouts(),
        )
        .await
        .unwrap_err();
        assert_eq!(img_err.code, ErrorCode::LaunchFailed);
        assert_eq!(img_err.reasons[0].code, ReasonCode::CapabilityUnavailable);
        assert_eq!(
            img_err.reasons[0].remedies[0].operation,
            Some(CapabilityId::PackagesInstall)
        );

        // 5. Emulator logs query returns paths and bounded tail lines
        let captured = emulator_logs(&snap, &id, Some(2)).await.unwrap();
        assert!(captured
            .stdout_path
            .as_value()
            .unwrap()
            .ends_with("stdout.log"));
        assert!(captured
            .stderr_path
            .as_value()
            .unwrap()
            .ends_with("stderr.log"));
        assert_eq!(
            captured.stdout_tail.as_value().map(String::as_str),
            Some("line2\nline3")
        );
        assert!(captured
            .stderr_tail
            .as_value()
            .unwrap()
            .contains("Broken AVD system path"));

        // 6. Lock conflict with a genuinely live other emulator maps to DeviceRunning
        fs::create_dir_all(&snap.paths.runtime_root).unwrap();
        fs::write(
            snap.paths.runtime_root.join("pid_7000.ini"),
            format!("avd.id={id}\nport.serial=5554\n"),
        )
        .unwrap();
        let live_conflict = start_with_backend(
            id.clone(),
            StartOptions {
                multi_instance: true,
                ..StartOptions::default()
            },
            snap.clone(),
            mpsc::unbounded_channel().0,
            CancellationToken::new(),
            Arc::new(CustomStderrBackend {
                stderr_text: "ERROR   | Running multiple emulators with the same AVD\n".into(),
                exit_immediately: true,
                other_live_pid: Some(7000),
            }),
            fast_timeouts(),
        )
        .await
        .unwrap_err();
        assert_eq!(live_conflict.code, ErrorCode::DeviceRunning);
        assert_eq!(
            live_conflict.reasons[0].remedies[0].operation,
            Some(CapabilityId::RuntimeStop)
        );
        let multi_logs = emulator_logs(&snap, &id, Some(2)).await.unwrap();
        assert!(multi_logs
            .stderr_path
            .as_value()
            .unwrap()
            .to_string_lossy()
            .contains(&format!("{id}/port-")));

        // Removing logs for `id` does not touch sibling `<id>-2` device logs
        let sibling_id = test_id("attr-2");
        let sibling_log = snap
            .paths
            .data_root
            .join("logs")
            .join(sibling_id.as_str())
            .join("stdout.log");
        fs::create_dir_all(sibling_log.parent().unwrap()).unwrap();
        fs::write(&sibling_log, "sibling\n").unwrap();
        remove_device_logs(&snap.paths.data_root, &id).unwrap();
        assert!(!snap.paths.data_root.join("logs").join(id.as_str()).exists());
        assert!(sibling_log.is_file());

        fs::remove_dir_all(root).unwrap();
    }
}
