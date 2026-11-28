use std::sync::{
    atomic::{AtomicU64, Ordering},
    OnceLock,
};
use std::{future::Future, pin::Pin, time::SystemTime};

use model::{Error, ErrorCode, Event, LogStream, OperationResult};
use process::CancellationToken;
use tokio::sync::{mpsc, oneshot, Mutex};

static PROCESS_START_NANOS: OnceLock<u128> = OnceLock::new();
static NEXT_OPERATION: AtomicU64 = AtomicU64::new(1);

/// Handle for consuming events, cancelling work, and obtaining one final result.
///
/// Work continues if the handle is dropped; call [`Operation::cancel`] to stop it.
/// An operation rejected before it starts emits no events and completes with its error.
#[derive(Debug)]
pub struct Operation {
    /// Unique operation identifier used across events, backups, and crash journals.
    pub id: String,
    events: Mutex<mpsc::UnboundedReceiver<Event>>,
    result: Mutex<Option<oneshot::Receiver<Result<OperationResult, Error>>>>,
    cancellation: CancellationToken,
}

impl Operation {
    fn next_id() -> String {
        let start = *PROCESS_START_NANOS.get_or_init(|| {
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos())
        });
        let seq = NEXT_OPERATION.fetch_add(1, Ordering::Relaxed);
        format!("op-{}-{start:x}-{seq}", std::process::id())
    }

    /// Creates an already-completed failed operation.
    pub fn failed(error: Error) -> Self {
        let (event_tx, events) = mpsc::unbounded_channel();
        let (result_tx, result) = oneshot::channel();
        let cancellation = CancellationToken::new();
        drop(event_tx);
        let _ = result_tx.send(Err(error));
        Self {
            id: Self::next_id(),
            events: Mutex::new(events),
            result: Mutex::new(Some(result)),
            cancellation,
        }
    }

    /// Creates an already-completed unsupported operation.
    pub fn not_implemented(what: impl AsRef<str>) -> Self {
        Self::failed(Error::not_implemented(what))
    }

    pub(crate) fn spawn<F>(run: F) -> Self
    where
        F: FnOnce(
                String,
                mpsc::UnboundedSender<Event>,
                CancellationToken,
            )
                -> Pin<Box<dyn Future<Output = Result<OperationResult, Error>> + Send>>
            + Send
            + 'static,
    {
        let id = Self::next_id();
        let (event_tx, events) = mpsc::unbounded_channel();
        let (result_tx, result) = oneshot::channel();
        let cancellation = CancellationToken::new();
        let operation = Self {
            id: id.clone(),
            events: Mutex::new(events),
            result: Mutex::new(Some(result)),
            cancellation: cancellation.clone(),
        };
        let task = run(id, event_tx, cancellation);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = result_tx.send(task.await);
            });
        } else {
            let _ = result_tx.send(Err(Error::new(
                ErrorCode::Internal,
                "an async runtime is required to start an operation",
            )));
        }
        operation
    }

    /// Waits for the next event, returning `None` after the event stream closes.
    pub async fn next_event(&self) -> Option<Event> {
        self.events.lock().await.recv().await
    }

    /// Requests cancellation. Repeated calls are safe.
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }

    /// Waits for and consumes the operation's final result.
    pub async fn result(&self) -> Result<OperationResult, Error> {
        let result = self.result.lock().await.take().ok_or_else(|| {
            Error::new(ErrorCode::Internal, "operation result was already consumed")
        })?;
        match result.await {
            Ok(result) => result,
            Err(_) => Err(Error::new(
                ErrorCode::Internal,
                "operation result was dropped",
            )),
        }
    }

    #[cfg(test)]
    pub(crate) fn cancellable() -> Self {
        let (event_tx, events) = mpsc::unbounded_channel();
        let (result_tx, result) = oneshot::channel();
        let cancellation = CancellationToken::new();
        let cancellation_for_task = cancellation.clone();
        tokio::spawn(async move {
            cancellation_for_task.cancelled().await;
            drop(event_tx);
            let _ = result_tx.send(Err(Error::new(ErrorCode::Cancelled, "operation cancelled")));
        });
        Self {
            id: Self::next_id(),
            events: Mutex::new(events),
            result: Mutex::new(Some(result)),
            cancellation,
        }
    }
}

pub(crate) fn start_step(
    events: &mpsc::UnboundedSender<Event>,
    step: &str,
    message: impl Into<String>,
) {
    let _ = events.send(Event::StepStarted {
        step: step.into(),
        message: message.into(),
    });
}

pub(crate) fn finish_step(
    events: &mpsc::UnboundedSender<Event>,
    step: &str,
    message: impl Into<String>,
) {
    let _ = events.send(Event::StepFinished {
        step: step.into(),
        message: message.into(),
    });
}

pub(crate) fn failed_step(mut error: Error, step: &str) -> Error {
    error.failed_step = Some(step.into());
    error
}

pub(crate) fn check_cancelled(cancellation: &CancellationToken) -> Result<(), Error> {
    if cancellation.is_cancelled() {
        Err(Error::new(ErrorCode::Cancelled, "operation cancelled"))
    } else {
        Ok(())
    }
}

pub(crate) fn emit_output(events: &mpsc::UnboundedSender<Event>, output: &process::Output) {
    for line in output.stdout.lines() {
        let _ = events.send(Event::Log {
            stream: LogStream::Stdout,
            line: line.into(),
        });
    }
    for line in output.stderr.lines() {
        let _ = events.send(Event::Log {
            stream: LogStream::Stderr,
            line: line.into(),
        });
    }
}
