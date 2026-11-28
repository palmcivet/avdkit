//! Thin adapters around the official Android command-line tools.

pub mod adb;
pub mod android;
pub mod avdmanager;
pub mod emulator;
#[cfg(test)]
mod fixture;
mod output;
pub mod sdkmanager;

use std::{collections::BTreeMap, path::PathBuf};

use model::{
    AndroidCliMetrics, Diagnostic, EnvironmentDiagnosticCode, EnvironmentSnapshot, Error,
    ErrorCode, Reason, ReasonCode, Remedy, ValueSource,
};
use process::{CancellationToken, CommandSpec, Output, Runner};

pub use output::NormalizedOutput;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Android,
    SdkManager,
    AvdManager,
    Emulator,
    Adb,
}

#[derive(Debug, Clone)]
pub struct Invocation {
    pub tool: Tool,
    pub executable: PathBuf,
    pub args: Vec<String>,
    pub environment: BTreeMap<String, String>,
    pub stdin: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolEnvironment {
    pub sdk_root: PathBuf,
    pub user_root: PathBuf,
    pub avd_root: PathBuf,
    pub java_home: Option<PathBuf>,
}

impl From<&EnvironmentSnapshot> for ToolEnvironment {
    fn from(snapshot: &EnvironmentSnapshot) -> Self {
        let java_probe_failed = snapshot.diagnostics.iter().any(|diag| {
            diag.code == EnvironmentDiagnosticCode::ProbeFailed
                && diag.values.iter().any(|val| val.name == "JAVA_HOME")
        });
        let java_home = if java_probe_failed {
            None
        } else {
            [
                ValueSource::CallerOverride,
                ValueSource::ProcessEnvironment,
                ValueSource::LoginShell,
                ValueSource::PlatformDefault,
            ]
            .into_iter()
            .find_map(|source| {
                snapshot
                    .environment
                    .iter()
                    .find(|entry| entry.name == "JAVA_HOME" && entry.source == source)
                    .map(|entry| PathBuf::from(&entry.value))
            })
        };
        Self {
            sdk_root: snapshot.paths.sdk_root.clone(),
            user_root: snapshot.paths.user_root.clone(),
            avd_root: snapshot.paths.avd_root.clone(),
            java_home,
        }
    }
}

impl ToolEnvironment {
    fn variables(&self) -> BTreeMap<String, String> {
        let sdk_root = self.sdk_root.to_string_lossy().into_owned();
        let mut variables = BTreeMap::from([
            ("ANDROID_HOME".into(), sdk_root.clone()),
            ("ANDROID_SDK_ROOT".into(), sdk_root),
            (
                "ANDROID_USER_HOME".into(),
                self.user_root.to_string_lossy().into_owned(),
            ),
            (
                "ANDROID_AVD_HOME".into(),
                self.avd_root.to_string_lossy().into_owned(),
            ),
        ]);
        if let Some(java_home) = &self.java_home {
            variables.insert("JAVA_HOME".into(), java_home.to_string_lossy().into_owned());
        }
        variables
    }
}

impl Invocation {
    pub fn android_discovery(executable: PathBuf, args: impl IntoIterator<Item = String>) -> Self {
        Self::android_discovery_with_metrics(executable, AndroidCliMetrics::Inherit, args)
    }

    pub fn android_discovery_with_metrics(
        executable: PathBuf,
        metrics: AndroidCliMetrics,
        args: impl IntoIterator<Item = String>,
    ) -> Self {
        let mut command_args = Vec::new();
        if metrics == AndroidCliMetrics::NoMetrics {
            command_args.push("--no-metrics".into());
        }
        command_args.extend(args);
        Self {
            tool: Tool::Android,
            executable,
            args: command_args,
            environment: BTreeMap::new(),
            stdin: None,
        }
    }

    pub fn android(
        executable: PathBuf,
        sdk_root: &std::path::Path,
        metrics: AndroidCliMetrics,
        args: impl IntoIterator<Item = String>,
    ) -> Self {
        let mut command_args = vec![format!("--sdk={}", sdk_root.to_string_lossy())];
        if metrics == AndroidCliMetrics::NoMetrics {
            command_args.push("--no-metrics".into());
        }
        command_args.extend(args);
        Self {
            tool: Tool::Android,
            executable,
            args: command_args,
            environment: BTreeMap::new(),
            stdin: None,
        }
    }

    pub fn sdkmanager(
        executable: PathBuf,
        sdk_root: &std::path::Path,
        args: impl IntoIterator<Item = String>,
    ) -> Self {
        let mut command_args = vec![format!("--sdk_root={}", sdk_root.to_string_lossy())];
        command_args.extend(args);
        Self {
            tool: Tool::SdkManager,
            executable,
            args: command_args,
            environment: BTreeMap::new(),
            stdin: None,
        }
    }

    pub fn avdmanager(executable: PathBuf, args: impl IntoIterator<Item = String>) -> Self {
        Self {
            tool: Tool::AvdManager,
            executable,
            args: args.into_iter().collect(),
            environment: BTreeMap::new(),
            stdin: None,
        }
    }

    pub fn emulator(executable: PathBuf, args: impl IntoIterator<Item = String>) -> Self {
        Self {
            tool: Tool::Emulator,
            executable,
            args: args.into_iter().collect(),
            environment: BTreeMap::new(),
            stdin: None,
        }
    }

    pub fn adb(executable: PathBuf, args: impl IntoIterator<Item = String>) -> Self {
        Self {
            tool: Tool::Adb,
            executable,
            args: args.into_iter().collect(),
            environment: BTreeMap::new(),
            stdin: None,
        }
    }

    pub fn with_environment(mut self, environment: &ToolEnvironment) -> Self {
        self.environment = environment.variables();
        self
    }

    pub fn with_variables(mut self, variables: impl IntoIterator<Item = (String, String)>) -> Self {
        self.environment.extend(variables);
        self
    }

    pub fn with_stdin(mut self, stdin: impl Into<Vec<u8>>) -> Self {
        self.stdin = Some(stdin.into());
        self
    }

    pub fn command(self) -> CommandSpec {
        CommandSpec {
            program: self.executable,
            args: self.args,
            environment: self.environment,
            stdin: self.stdin,
            ..CommandSpec::default()
        }
    }
}

pub async fn execute(runner: &Runner, invocation: Invocation) -> Result<Output, Error> {
    runner.run(invocation.command()).await
}

pub async fn execute_cancellable(
    runner: &Runner,
    invocation: Invocation,
    cancellation: &CancellationToken,
) -> Result<Output, Error> {
    runner
        .run_cancellable(invocation.command(), cancellation)
        .await
}

pub(crate) fn unrecognized(output: &Output, message: impl Into<String>) -> Error {
    error_with_diagnostic(output, ErrorCode::ToolOutputUnrecognized, message)
}

pub(crate) fn error_with_diagnostic(
    output: &Output,
    code: ErrorCode,
    message: impl Into<String>,
) -> Error {
    let mut error = Error::new(code, message);
    error.diagnostic = Some(Box::new(Diagnostic {
        command: None,
        stdout: Some(output.stdout.clone()),
        stderr: Some(output.stderr.clone()),
        exit_status: output.status,
    }));
    error
}

pub(crate) fn is_cmdline_tools_java_error(lower_line: &str) -> bool {
    lower_line.contains("java_home is set to an invalid directory")
        || lower_line.contains("java_home is not set and no 'java' command could be found")
        || lower_line.contains("this tool requires jdk")
        || lower_line.contains("unable to locate a java runtime")
}

pub(crate) fn java_not_ready_error(output: &Output, tool_name: &str) -> Error {
    let message = format!("Java 17 or later is required to run {tool_name}");
    let mut error = error_with_diagnostic(output, ErrorCode::PreconditionFailed, message.clone());
    error.reasons = vec![Reason::with_remedies(
        ReasonCode::ToolNotReady,
        message,
        vec![Remedy::manual(
            "install Java 17 or later and ensure JAVA_HOME or `java` is on PATH",
            None,
        )],
    )];
    error
}

pub(crate) fn is_cmdline_tools_progress_prefix(line: &str) -> bool {
    line.starts_with("Loading package information")
        || line.starts_with("Loading local repository")
        || line.starts_with("Warning:")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn android_invocation_always_pins_the_sdk_root() {
        let invocation = Invocation::android(
            PathBuf::from("/bin/android"),
            Path::new("/sdk"),
            AndroidCliMetrics::Inherit,
            ["sdk".into(), "list".into()],
        );
        assert_eq!(
            invocation.args,
            ["--sdk=/sdk", "sdk", "list"]
                .into_iter()
                .map(String::from)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn android_invocation_only_disables_metrics_when_requested() {
        let invocation = Invocation::android(
            PathBuf::from("/bin/android"),
            Path::new("/sdk"),
            AndroidCliMetrics::NoMetrics,
            ["info".into()],
        );
        assert_eq!(
            invocation.args,
            ["--sdk=/sdk", "--no-metrics", "info"]
                .into_iter()
                .map(String::from)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn tool_environment_is_injected_per_command() {
        let environment = ToolEnvironment {
            sdk_root: PathBuf::from("/sdk"),
            user_root: PathBuf::from("/user"),
            avd_root: PathBuf::from("/avd"),
            java_home: Some(PathBuf::from("/java")),
        };
        let command = Invocation::adb(PathBuf::from("/bin/adb"), ["devices".into()])
            .with_environment(&environment)
            .command();
        assert_eq!(command.environment["ANDROID_HOME"], "/sdk");
        assert_eq!(command.environment["ANDROID_SDK_ROOT"], "/sdk");
        assert_eq!(command.environment["ANDROID_USER_HOME"], "/user");
        assert_eq!(command.environment["ANDROID_AVD_HOME"], "/avd");
        assert_eq!(command.environment["JAVA_HOME"], "/java");
    }
}
