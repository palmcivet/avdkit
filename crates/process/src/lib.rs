//! Process execution primitives shared by tool drivers.

use std::{
    collections::BTreeMap,
    fs::OpenOptions,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use model::{Error, ErrorCode, LogStream};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::watch,
    time::sleep,
};

pub type StreamObserver = Arc<dyn Fn(LogStream, &str) + Send + Sync>;

#[derive(Debug, Clone, Default)]
pub struct CommandSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub environment: BTreeMap<String, String>,
    pub current_dir: Option<PathBuf>,
    pub stdin: Option<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub struct Output {
    pub status: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, Clone)]
pub struct Runner {
    pub default_timeout: Duration,
}

#[derive(Debug)]
pub struct DetachedProcess {
    child: tokio::process::Child,
    pid: u32,
}

impl DetachedProcess {
    pub fn id(&self) -> u32 {
        self.pid
    }

    pub fn try_wait(&mut self) -> Result<Option<Option<i32>>, Error> {
        self.child
            .try_wait()
            .map(|status| status.map(|status| status.code()))
            .map_err(wait_error)
    }
}

#[derive(Debug, Clone)]
pub struct CancellationToken {
    cancelled: watch::Sender<bool>,
}

impl Default for CancellationToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancellationToken {
    pub fn new() -> Self {
        let (cancelled, _) = watch::channel(false);
        Self { cancelled }
    }

    pub fn cancel(&self) {
        self.cancelled.send_replace(true);
    }

    pub fn is_cancelled(&self) -> bool {
        *self.cancelled.borrow()
    }

    pub async fn cancelled(&self) {
        let mut cancelled = self.cancelled.subscribe();
        if *cancelled.borrow() {
            return;
        }
        let _ = cancelled.changed().await;
    }
}

impl Default for Runner {
    fn default() -> Self {
        Self {
            default_timeout: Duration::from_secs(30),
        }
    }
}

impl Runner {
    pub async fn run(&self, spec: CommandSpec) -> Result<Output, Error> {
        self.run_with_timeout(spec, self.default_timeout).await
    }

    pub fn spawn_detached(
        &self,
        spec: CommandSpec,
        stdout_path: &Path,
        stderr_path: &Path,
        cancellation: &CancellationToken,
    ) -> Result<DetachedProcess, Error> {
        if cancellation.is_cancelled() {
            return Err(cancelled_error());
        }
        let stdout = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(stdout_path)
            .map_err(|error| Error::new(ErrorCode::Internal, error.to_string()))?;
        let stderr = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(stderr_path)
            .map_err(|error| Error::new(ErrorCode::Internal, error.to_string()))?;
        let mut command = Command::new(&spec.program);
        command
            .args(&spec.args)
            .envs(&spec.environment)
            .stdin(std::process::Stdio::null())
            .stdout(stdout)
            .stderr(stderr)
            .kill_on_drop(false);
        platform::prepare_detached_child(command.as_std_mut()).map_err(platform_error)?;
        if let Some(current_dir) = &spec.current_dir {
            command.current_dir(current_dir);
        }
        let child = command.spawn().map_err(spawn_error)?;
        let pid = child
            .id()
            .ok_or_else(|| Error::new(ErrorCode::Internal, "detached process has no identifier"))?;
        Ok(DetachedProcess { child, pid })
    }

    pub async fn run_cancellable(
        &self,
        spec: CommandSpec,
        cancellation: &CancellationToken,
    ) -> Result<Output, Error> {
        self.run_cancellable_with_timeout(spec, self.default_timeout, cancellation)
            .await
    }

    pub async fn run_with_timeout(
        &self,
        spec: CommandSpec,
        duration: Duration,
    ) -> Result<Output, Error> {
        self.run_controlled(spec, duration, None, None).await
    }

    pub async fn run_cancellable_with_timeout(
        &self,
        spec: CommandSpec,
        duration: Duration,
        cancellation: &CancellationToken,
    ) -> Result<Output, Error> {
        self.run_controlled(spec, duration, Some(cancellation), None)
            .await
    }

    pub async fn run_streaming(
        &self,
        spec: CommandSpec,
        cancellation: &CancellationToken,
        observer: StreamObserver,
    ) -> Result<Output, Error> {
        self.run_streaming_with_timeout(spec, self.default_timeout, cancellation, observer)
            .await
    }

    pub async fn run_streaming_with_timeout(
        &self,
        spec: CommandSpec,
        duration: Duration,
        cancellation: &CancellationToken,
        observer: StreamObserver,
    ) -> Result<Output, Error> {
        self.run_controlled(spec, duration, Some(cancellation), Some(observer))
            .await
    }

    async fn run_controlled(
        &self,
        spec: CommandSpec,
        duration: Duration,
        cancellation: Option<&CancellationToken>,
        observer: Option<StreamObserver>,
    ) -> Result<Output, Error> {
        if cancellation.is_some_and(CancellationToken::is_cancelled) {
            return Err(cancelled_error());
        }

        let mut command = Command::new(&spec.program);
        command
            .args(&spec.args)
            .envs(&spec.environment)
            .kill_on_drop(true);
        platform::prepare_child(command.as_std_mut());
        if let Some(current_dir) = &spec.current_dir {
            command.current_dir(current_dir);
        }

        let mut child = command
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .stdin(if spec.stdin.is_some() {
                std::process::Stdio::piped()
            } else {
                std::process::Stdio::null()
            })
            .spawn()
            .map_err(spawn_error)?;
        let mut process_group = child.id().map(platform::ProcessGroup::for_child);

        let stdin_pipe = child.stdin.take();
        let stdin_input = spec.stdin;
        let stdout_pipe = child
            .stdout
            .take()
            .ok_or_else(|| Error::new(ErrorCode::Internal, "missing child stdout pipe"))?;
        let stderr_pipe = child
            .stderr
            .take()
            .ok_or_else(|| Error::new(ErrorCode::Internal, "missing child stderr pipe"))?;

        let collect = async {
            let stdout_observer = observer.clone();
            let stderr_observer = observer;
            let (_, status, stdout, stderr) = tokio::try_join!(
                write_stdin(stdin_pipe, stdin_input),
                async { child.wait().await.map_err(wait_error) },
                read_stream(stdout_pipe, LogStream::Stdout, stdout_observer),
                read_stream(stderr_pipe, LogStream::Stderr, stderr_observer),
            )?;
            Ok::<Output, Error>(Output {
                status: status.code(),
                stdout,
                stderr,
            })
        };

        let result = if let Some(cancellation) = cancellation {
            tokio::select! {
                biased;
                _ = cancellation.cancelled() => Err(cancelled_error()),
                _ = sleep(duration) => Err(timeout_error(duration)),
                result = collect => result,
            }
        } else {
            tokio::select! {
                biased;
                _ = sleep(duration) => Err(timeout_error(duration)),
                result = collect => result,
            }
        };

        match result {
            Ok(output) => {
                if let Some(group) = &mut process_group {
                    group.disarm();
                }
                Ok(output)
            }
            Err(error) => Err(error),
        }
    }
}

async fn write_stdin(
    pipe: Option<tokio::process::ChildStdin>,
    input: Option<Vec<u8>>,
) -> Result<(), Error> {
    let (Some(mut pipe), Some(input)) = (pipe, input) else {
        return Ok(());
    };
    match pipe.write_all(&input).await {
        Ok(()) => match pipe.shutdown().await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
            Err(error) => Err(Error::new(ErrorCode::Internal, error.to_string())),
        },
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        Err(error) => Err(Error::new(ErrorCode::Internal, error.to_string())),
    }
}

async fn read_stream<R: AsyncRead + Unpin>(
    mut reader: R,
    stream: LogStream,
    observer: Option<StreamObserver>,
) -> Result<String, Error> {
    let mut full = Vec::new();
    let mut pending = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        let count = reader.read(&mut chunk).await.map_err(wait_error)?;
        if count == 0 {
            break;
        }
        let slice = &chunk[..count];
        full.extend_from_slice(slice);
        if let Some(observer) = &observer {
            for &byte in slice {
                if byte == b'\n' || byte == b'\r' {
                    emit_pending_segment(&mut pending, stream, observer);
                } else {
                    pending.push(byte);
                }
            }
        }
    }
    if let Some(observer) = &observer {
        emit_pending_segment(&mut pending, stream, observer);
    }
    Ok(String::from_utf8_lossy(&full).into_owned())
}

fn emit_pending_segment(pending: &mut Vec<u8>, stream: LogStream, observer: &StreamObserver) {
    if pending.is_empty() {
        return;
    }
    let text = String::from_utf8_lossy(pending);
    let trimmed = text.trim();
    if !trimmed.is_empty() {
        observer(stream, trimmed);
    }
    pending.clear();
}

fn spawn_error(error: std::io::Error) -> Error {
    let code = if error.kind() == std::io::ErrorKind::NotFound {
        ErrorCode::ToolNotFound
    } else {
        ErrorCode::Internal
    };
    Error::new(code, error.to_string())
}

/// Maps a platform primitive failure, keeping unsupported platforms distinguishable.
pub fn platform_error(error: std::io::Error) -> Error {
    let code = if error.kind() == std::io::ErrorKind::Unsupported {
        ErrorCode::PlatformNotSupported
    } else {
        ErrorCode::Internal
    };
    Error::new(code, error.to_string())
}

fn wait_error(error: std::io::Error) -> Error {
    Error::new(ErrorCode::Internal, error.to_string())
}

fn cancelled_error() -> Error {
    Error::new(ErrorCode::Cancelled, "command cancelled")
}

fn timeout_error(duration: Duration) -> Error {
    Error::new(
        ErrorCode::Timeout,
        format!("command timed out after {duration:?}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, thread};

    const HELPER_MODE: &str = "PROCESS_TEST_MODE";

    fn helper_spec(mode: &str) -> CommandSpec {
        CommandSpec {
            program: env::current_exe().unwrap(),
            args: vec![
                "--exact".into(),
                "tests::process_helper".into(),
                "--nocapture".into(),
            ],
            environment: [(HELPER_MODE.into(), mode.into())].into(),
            ..CommandSpec::default()
        }
    }

    #[test]
    fn process_helper() {
        match env::var(HELPER_MODE).as_deref() {
            Ok("output") => {
                println!("helper stdout");
                eprintln!("helper stderr");
            }
            Ok("stream") => {
                use std::io::Write;
                print!("step 1\rstep 2\n");
                std::io::stdout().flush().unwrap();
                eprintln!("warn 1");
            }
            Ok("sleep") => thread::sleep(Duration::from_secs(120)),
            Ok("early_exit") => {
                eprintln!("early failure before reading stdin");
                std::process::exit(1);
            }
            _ => {}
        }
    }

    #[tokio::test]
    async fn ignores_broken_pipe_when_child_exits_before_consuming_stdin() {
        let mut spec = helper_spec("early_exit");
        spec.stdin = Some(vec![b'y'; 512 * 1024]);
        let output = Runner::default().run(spec).await.unwrap();
        assert_eq!(output.status, Some(1));
        assert!(output.stderr.contains("early failure before reading stdin"));
    }

    #[tokio::test]
    async fn streams_output_segments_and_retains_full_output() {
        let observed = Arc::new(std::sync::Mutex::new(Vec::<(LogStream, String)>::new()));
        let observed_for_cb = Arc::clone(&observed);
        let cancellation = CancellationToken::new();
        let output = Runner::default()
            .run_streaming(
                helper_spec("stream"),
                &cancellation,
                Arc::new(move |stream, line| {
                    observed_for_cb.lock().unwrap().push((stream, line.into()));
                }),
            )
            .await
            .unwrap();
        assert_eq!(output.status, Some(0));
        assert!(output.stdout.contains("step 1\rstep 2"));
        let lines = observed.lock().unwrap();
        assert!(lines
            .iter()
            .any(|(stream, line)| *stream == LogStream::Stdout && line == "step 1"));
        assert!(lines
            .iter()
            .any(|(stream, line)| *stream == LogStream::Stdout && line == "step 2"));
        assert!(lines
            .iter()
            .any(|(stream, line)| *stream == LogStream::Stderr && line == "warn 1"));
    }

    #[tokio::test]
    async fn captures_output_and_status() {
        let output = Runner::default().run(helper_spec("output")).await.unwrap();
        assert_eq!(output.status, Some(0));
        assert!(output.stdout.contains("helper stdout"));
        assert!(output.stderr.contains("helper stderr"));
    }

    #[tokio::test]
    async fn rejects_a_cancelled_command_before_spawning() {
        let cancellation = CancellationToken::new();
        cancellation.cancel();
        let error = Runner::default()
            .run_cancellable(
                CommandSpec {
                    program: PathBuf::from("definitely-does-not-exist"),
                    ..CommandSpec::default()
                },
                &cancellation,
            )
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::Cancelled);
    }

    #[tokio::test]
    async fn cancels_a_running_command() {
        let runner = Runner::default();
        let cancellation = CancellationToken::new();
        let cancellation_for_task = cancellation.clone();
        let task = tokio::spawn(async move {
            runner
                .run_cancellable(helper_spec("sleep"), &cancellation_for_task)
                .await
        });
        sleep(Duration::from_millis(100)).await;
        cancellation.cancel();

        let error = task.await.unwrap().unwrap_err();
        assert_eq!(error.code, ErrorCode::Cancelled);
    }

    #[tokio::test]
    async fn times_out_a_running_command() {
        let error = Runner::default()
            .run_with_timeout(helper_spec("sleep"), Duration::from_millis(50))
            .await
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::Timeout);
    }

    #[tokio::test]
    async fn detached_process_writes_logs_without_pipes() {
        let root = env::temp_dir().join(format!("detached-process-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let stdout = root.join("stdout.log");
        let stderr = root.join("stderr.log");
        let cancellation = CancellationToken::new();
        let mut process = Runner::default()
            .spawn_detached(helper_spec("output"), &stdout, &stderr, &cancellation)
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while process.try_wait().unwrap().is_none() {
            assert!(tokio::time::Instant::now() < deadline);
            sleep(Duration::from_millis(10)).await;
        }
        assert!(std::fs::read_to_string(stdout)
            .unwrap()
            .contains("helper stdout"));
        assert!(std::fs::read_to_string(stderr)
            .unwrap()
            .contains("helper stderr"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
