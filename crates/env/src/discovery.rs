use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    str::FromStr,
    time::Duration,
};

use model::{
    AndroidCliMetrics, Diagnostic, EnvironmentDiagnostic, EnvironmentDiagnosticCode,
    EnvironmentSnapshot, EnvironmentValue, Error, ErrorCode, Field, IncompletePlan, Package,
    PackageId, Platform, Reason, ReasonCode, Revision, ToolNames, ToolSource, ToolState,
    ToolStatus, ValueSource,
};
use process::{CommandSpec, Runner};

const RELEVANT_ENVIRONMENT: &[&str] = &[
    "PATH",
    "HOME",
    "XDG_DATA_HOME",
    "JAVA_HOME",
    "ANDROID_SDK_ROOT",
    "ANDROID_HOME",
    "ANDROID_USER_HOME",
    "ANDROID_AVD_HOME",
    "SHELL",
];

const MIN_CMDLINE_TOOLS_JAVA_MAJOR: u32 = 17;

#[derive(Debug, Clone, PartialEq, Eq)]
enum JavaAvailability {
    Available,
    Unavailable { message: String },
}

#[derive(Debug)]
struct SdkSelection {
    path: PathBuf,
    source: ValueSource,
    diagnostics: Vec<EnvironmentDiagnostic>,
}

#[derive(Debug, Default)]
struct SdkScan {
    tools: Vec<ToolStatus>,
    legacy_tools: Vec<ToolStatus>,
    packages: Vec<Package>,
    diagnostics: Vec<EnvironmentDiagnostic>,
}

pub async fn probe(sdk_root: Option<PathBuf>) -> Result<EnvironmentSnapshot, Error> {
    probe_with_options(
        sdk_root,
        Duration::from_secs(30),
        AndroidCliMetrics::Inherit,
    )
    .await
}

pub async fn probe_with_options(
    sdk_root: Option<PathBuf>,
    command_timeout: Duration,
    metrics: AndroidCliMetrics,
) -> Result<EnvironmentSnapshot, Error> {
    let process_environment = platform::process_environment();
    let runner = Runner {
        default_timeout: command_timeout,
    };
    let (login_environment, mut diagnostics) =
        read_login_shell_environment(&runner, &process_environment).await;
    let (merged_environment, mut values, merge_diagnostics) =
        merge_environment(&process_environment, &login_environment);
    diagnostics.extend(merge_diagnostics);

    let description_environment = merged_environment.clone();
    let mut description = tokio::task::spawn_blocking(move || {
        platform::describe_with_environment(&description_environment)
    })
    .await
    .map_err(|error| {
        Error::new(
            ErrorCode::Internal,
            format!("platform environment probe failed: {error}"),
        )
    })?;

    let (
        (java_availability, inferred_java_home, java_diagnostics),
        (android_status, android_sdk_root, android_diagnostics),
    ) = tokio::join!(
        probe_java(&runner, &merged_environment, &values),
        probe_android(&runner, &merged_environment, &description, metrics),
    );
    if let Some(java_value) = inferred_java_home {
        values.push(java_value);
    }
    diagnostics.extend(java_diagnostics);
    diagnostics.extend(android_diagnostics);

    let selection = select_sdk_root(
        sdk_root,
        &merged_environment,
        &values,
        android_sdk_root,
        description.paths.sdk_root.clone(),
    );
    description.paths.sdk_root = selection.path;
    diagnostics.extend(selection.diagnostics);

    let sdk_root = description.paths.sdk_root.clone();
    let data_root = description.paths.data_root.clone();
    let tool_names = description.tools.clone();
    let host_platform = description.host.platform;
    let android_status = android_status.unwrap_or_else(|| {
        missing_tool(
            description.tools.android.clone(),
            host_platform,
            &sdk_root,
            &description.tools,
        )
    });
    let (scan, incomplete_plans) = tokio::task::spawn_blocking(move || {
        let mut scan =
            scan_sdk_with_java(&sdk_root, &tool_names, host_platform, &java_availability);
        let incomplete_plans = scan_incomplete_plans(&data_root, &mut scan.diagnostics);
        (scan, incomplete_plans)
    })
    .await
    .map_err(|error| {
        Error::new(
            ErrorCode::Internal,
            format!("SDK filesystem probe failed: {error}"),
        )
    })?;
    diagnostics.extend(scan.diagnostics);

    let mut tools = vec![android_status];
    tools.extend(scan.tools);

    Ok(EnvironmentSnapshot {
        host: description.host,
        paths: description.paths,
        sdk_root_source: selection.source,
        environment: values,
        tool_names: description.tools,
        tools,
        legacy_tools: scan.legacy_tools,
        installed_packages: scan.packages,
        incomplete_plans,
        diagnostics,
    })
}

async fn read_login_shell_environment(
    runner: &Runner,
    process_environment: &BTreeMap<String, String>,
) -> (BTreeMap<String, String>, Vec<EnvironmentDiagnostic>) {
    let Some(shell) = platform::login_shell(process_environment) else {
        return (BTreeMap::new(), Vec::new());
    };
    let result = runner
        .run(CommandSpec {
            program: shell.program,
            args: shell.args,
            ..CommandSpec::default()
        })
        .await;
    match result {
        Ok(output) if output.status == Some(0) => (parse_environment(&output.stdout), Vec::new()),
        Ok(output) => (
            BTreeMap::new(),
            vec![EnvironmentDiagnostic {
                code: EnvironmentDiagnosticCode::ProbeFailed,
                message: "login shell environment probe failed".into(),
                values: vec![EnvironmentValue {
                    name: "exit_status".into(),
                    value: output
                        .status
                        .map_or_else(|| "signal".into(), |status| status.to_string()),
                    source: ValueSource::LoginShell,
                }],
            }],
        ),
        Err(error) => (
            BTreeMap::new(),
            vec![error_diagnostic(
                "login shell environment probe failed",
                error,
            )],
        ),
    }
}

fn parse_environment(output: &str) -> BTreeMap<String, String> {
    output
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

fn merge_environment(
    process: &BTreeMap<String, String>,
    login: &BTreeMap<String, String>,
) -> (
    BTreeMap<String, String>,
    Vec<EnvironmentValue>,
    Vec<EnvironmentDiagnostic>,
) {
    let mut merged = login.clone();
    merged.extend(process.clone());
    if process.contains_key("PATH") || login.contains_key("PATH") {
        let mut paths = Vec::new();
        let mut seen = BTreeSet::new();
        for value in [process.get("PATH"), login.get("PATH")]
            .into_iter()
            .flatten()
        {
            for path in std::env::split_paths(value) {
                if seen.insert(path.clone()) {
                    paths.push(path);
                }
            }
        }
        if let Ok(value) = std::env::join_paths(paths) {
            merged.insert("PATH".into(), value.to_string_lossy().into_owned());
        }
    }
    let mut values = Vec::new();
    let mut diagnostics = Vec::new();
    for name in RELEVANT_ENVIRONMENT {
        if let Some(value) = process.get(*name) {
            values.push(EnvironmentValue {
                name: (*name).into(),
                value: value.clone(),
                source: ValueSource::ProcessEnvironment,
            });
        }
        if let Some(value) = login.get(*name) {
            values.push(EnvironmentValue {
                name: (*name).into(),
                value: value.clone(),
                source: ValueSource::LoginShell,
            });
        }
        if (name.starts_with("ANDROID_") || *name == "JAVA_HOME")
            && process.get(*name).is_some()
            && login.get(*name).is_some()
            && process.get(*name) != login.get(*name)
        {
            diagnostics.push(EnvironmentDiagnostic {
                code: EnvironmentDiagnosticCode::SourceConflict,
                message: format!("{name} differs between the process and login shell"),
                values: vec![
                    EnvironmentValue {
                        name: (*name).into(),
                        value: process[*name].clone(),
                        source: ValueSource::ProcessEnvironment,
                    },
                    EnvironmentValue {
                        name: (*name).into(),
                        value: login[*name].clone(),
                        source: ValueSource::LoginShell,
                    },
                ],
            });
        }
    }
    (merged, values, diagnostics)
}

fn select_sdk_root(
    caller: Option<PathBuf>,
    environment: &BTreeMap<String, String>,
    environment_values: &[EnvironmentValue],
    android_cli: Option<PathBuf>,
    platform_default: PathBuf,
) -> SdkSelection {
    let mut candidates = Vec::new();
    if let Some(path) = caller {
        candidates.push((
            path,
            ValueSource::CallerOverride,
            "caller sdk_root".to_owned(),
        ));
    }
    // `ANDROID_SDK_ROOT` is deprecated in favor of `ANDROID_HOME`.
    for name in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(value) = environment.get(name) {
            candidates.push((
                PathBuf::from(value),
                value_source(environment_values, name),
                name.to_owned(),
            ));
        }
    }
    if let Some(path) = android_cli {
        candidates.push((path, ValueSource::AndroidCli, "android info sdk".into()));
    }
    candidates.push((
        platform_default,
        ValueSource::PlatformDefault,
        "platform default".into(),
    ));

    let (path, source, _) = candidates[0].clone();
    let conflicting = candidates
        .iter()
        .filter(|(candidate, _, _)| candidate != &path)
        .map(|(candidate, source, name)| EnvironmentValue {
            name: name.clone(),
            value: candidate.to_string_lossy().into_owned(),
            source: *source,
        })
        .collect::<Vec<_>>();
    let diagnostics = if conflicting.is_empty() {
        Vec::new()
    } else {
        let mut values = vec![EnvironmentValue {
            name: "selected sdk_root".into(),
            value: path.to_string_lossy().into_owned(),
            source,
        }];
        values.extend(conflicting);
        vec![EnvironmentDiagnostic {
            code: EnvironmentDiagnosticCode::SourceConflict,
            message: "SDK root sources disagree; the highest-priority value was selected".into(),
            values,
        }]
    };
    SdkSelection {
        path,
        source,
        diagnostics,
    }
}

fn value_source(values: &[EnvironmentValue], name: &str) -> ValueSource {
    values
        .iter()
        .find(|value| value.name == name)
        .map_or(ValueSource::ProcessEnvironment, |value| value.source)
}

fn locate_in_path(name: &str, path: Option<&str>) -> Option<PathBuf> {
    let candidate = PathBuf::from(name);
    if candidate.is_absolute() && candidate.is_file() {
        return Some(candidate);
    }
    path.into_iter()
        .flat_map(std::env::split_paths)
        .map(|directory| directory.join(name))
        .find(|candidate| candidate.is_file())
}

async fn probe_android(
    runner: &Runner,
    merged_environment: &BTreeMap<String, String>,
    description: &platform::Description,
    metrics: AndroidCliMetrics,
) -> (
    Option<ToolStatus>,
    Option<PathBuf>,
    Vec<EnvironmentDiagnostic>,
) {
    let mut diagnostics = Vec::new();
    let Some(path) = locate_in_path(
        &description.tools.android,
        merged_environment.get("PATH").map(String::as_str),
    ) else {
        return (None, None, diagnostics);
    };

    let version_output = drivers::execute(
        runner,
        drivers::Invocation::android_discovery_with_metrics(
            path.clone(),
            metrics,
            ["--version".into()],
        )
        .with_variables(merged_environment.clone()),
    )
    .await;

    match version_output {
        Ok(output) => match drivers::android::parse_version(&output) {
            Ok(version) => {
                let status = ToolStatus {
                    name: description.tools.android.clone(),
                    path: Some(path.clone()),
                    version: Field::present(version),
                    state: ToolState::Available,
                    source: Some(ToolSource::SearchPath),
                    package: None,
                    reasons: Vec::new(),
                    diagnostic: None,
                };
                let sdk_root = match drivers::execute(
                    runner,
                    drivers::Invocation::android_discovery_with_metrics(
                        path,
                        metrics,
                        ["info".into(), "sdk".into()],
                    )
                    .with_variables(merged_environment.clone()),
                )
                .await
                {
                    Ok(output) => match drivers::android::parse_sdk_root(&output) {
                        Ok(path) => Some(path),
                        Err(error) => {
                            diagnostics.push(error_diagnostic(
                                "Android CLI could not report its SDK root",
                                error,
                            ));
                            None
                        }
                    },
                    Err(error) => {
                        diagnostics
                            .push(error_diagnostic("Android CLI SDK root probe failed", error));
                        None
                    }
                };
                (Some(status), sdk_root, diagnostics)
            }
            Err(error) => (
                Some(unavailable_android_tool(
                    path,
                    error,
                    description.host.platform,
                    &description.paths.sdk_root,
                    &description.tools,
                )),
                None,
                diagnostics,
            ),
        },
        Err(error) => (
            Some(unavailable_android_tool(
                path,
                error,
                description.host.platform,
                &description.paths.sdk_root,
                &description.tools,
            )),
            None,
            diagnostics,
        ),
    }
}

async fn probe_java(
    runner: &Runner,
    merged_environment: &BTreeMap<String, String>,
    values: &[EnvironmentValue],
) -> (
    JavaAvailability,
    Option<EnvironmentValue>,
    Vec<EnvironmentDiagnostic>,
) {
    let java_exe = platform::java_executable_name();
    if let Some(configured_home) = merged_environment.get("JAVA_HOME") {
        let source = value_source(values, "JAVA_HOME");
        let fail = |message: String| {
            let diagnostic = EnvironmentDiagnostic {
                code: EnvironmentDiagnosticCode::ProbeFailed,
                message: message.clone(),
                values: vec![EnvironmentValue {
                    name: "JAVA_HOME".into(),
                    value: configured_home.clone(),
                    source,
                }],
            };
            (
                JavaAvailability::Unavailable { message },
                None,
                vec![diagnostic],
            )
        };

        let home_path = Path::new(configured_home);
        let java_bin = home_path.join("bin").join(java_exe);
        if !home_path.is_absolute() || !java_bin.is_file() {
            return fail(format!(
                "JAVA_HOME ({configured_home}) does not contain a valid {java_exe} executable"
            ));
        }
        return match run_java_probe(runner, &java_bin, merged_environment).await {
            Ok((major, _, _)) if major >= MIN_CMDLINE_TOOLS_JAVA_MAJOR => {
                (JavaAvailability::Available, None, Vec::new())
            }
            Ok((_, version_text, _)) => fail(format!(
                "cmdline-tools requires Java {MIN_CMDLINE_TOOLS_JAVA_MAJOR} or later, but JAVA_HOME has Java {version_text}"
            )),
            Err(reason) => fail(format!("JAVA_HOME ({configured_home}) probe failed: {reason}")),
        };
    }

    let unavailable =
        |message: String| (JavaAvailability::Unavailable { message }, None, Vec::new());
    let Some(java_bin) =
        locate_in_path(java_exe, merged_environment.get("PATH").map(String::as_str))
    else {
        return unavailable(format!(
            "Java {MIN_CMDLINE_TOOLS_JAVA_MAJOR} or later (JAVA_HOME or `{java_exe}` on PATH) was not found"
        ));
    };

    match run_java_probe(runner, &java_bin, merged_environment).await {
        Ok((major, _, reported_home)) if major >= MIN_CMDLINE_TOOLS_JAVA_MAJOR => {
            let resolved_home = reported_home.or_else(|| {
                java_bin
                    .parent()
                    .and_then(Path::parent)
                    .filter(|candidate| {
                        *candidate != Path::new("/usr")
                            && candidate.join("bin").join(java_exe).is_file()
                    })
                    .map(Path::to_path_buf)
            });
            let inferred = resolved_home.map(|home| EnvironmentValue {
                name: "JAVA_HOME".into(),
                value: home.to_string_lossy().into_owned(),
                source: ValueSource::PlatformDefault,
            });
            (JavaAvailability::Available, inferred, Vec::new())
        }
        Ok((_, version_text, _)) => unavailable(format!(
            "cmdline-tools requires Java {MIN_CMDLINE_TOOLS_JAVA_MAJOR} or later, but found Java {version_text}"
        )),
        Err(_) => unavailable(format!(
            "Java {MIN_CMDLINE_TOOLS_JAVA_MAJOR} or later (JAVA_HOME or `{java_exe}` on PATH) was not found"
        )),
    }
}

async fn run_java_probe(
    runner: &Runner,
    java_bin: &Path,
    environment: &BTreeMap<String, String>,
) -> Result<(u32, String, Option<PathBuf>), String> {
    let output = runner
        .run(CommandSpec {
            program: java_bin.to_path_buf(),
            args: vec!["-XshowSettings:properties".into(), "-version".into()],
            environment: environment.clone(),
            ..CommandSpec::default()
        })
        .await
        .map_err(|error| error.message)?;
    parse_java_probe(&output)
}

fn parse_java_probe(output: &process::Output) -> Result<(u32, String, Option<PathBuf>), String> {
    if output.status != Some(0) {
        return Err("java exited with a non-zero status".into());
    }
    let mut java_home = None;
    let mut spec_version = None;
    let mut full_version = None;
    let mut banner_version = None;

    for line in output.stderr.lines().chain(output.stdout.lines()) {
        let trimmed = line.trim();
        if let Some((key, value)) = trimmed.split_once('=') {
            let key = key.trim();
            let value = value.trim();
            match key {
                "java.home" if !value.is_empty() => {
                    java_home = Some(PathBuf::from(value));
                }
                "java.specification.version" if !value.is_empty() => {
                    spec_version = Some(value.to_owned());
                }
                "java.version" if !value.is_empty() => {
                    full_version = Some(value.to_owned());
                }
                _ => {}
            }
        } else if banner_version.is_none() && trimmed.contains("version \"") {
            if let Some(after) = trimmed.split_once("version \"").map(|(_, after)| after) {
                if let Some((ver, _)) = after.split_once('"') {
                    banner_version = Some(ver.to_owned());
                }
            }
        }
    }

    let version_text = full_version
        .or(spec_version.clone())
        .or(banner_version)
        .ok_or_else(|| "could not parse Java version".to_owned())?;
    let major = spec_version
        .as_deref()
        .and_then(parse_java_major)
        .or_else(|| parse_java_major(&version_text))
        .ok_or_else(|| format!("invalid Java version {version_text}"))?;
    Ok((major, version_text, java_home))
}

fn parse_java_major(version: &str) -> Option<u32> {
    let trimmed = version.trim();
    let major_token = if let Some(rest) = trimmed.strip_prefix("1.") {
        rest.split(['.', '_', '-', '+']).next()?
    } else {
        trimmed.split(['.', '_', '-', '+']).next()?
    };
    major_token.parse::<u32>().ok()
}

fn java_availability_from_snapshot(snapshot: &EnvironmentSnapshot) -> JavaAvailability {
    if let Some(diag) = snapshot.diagnostics.iter().find(|diag| {
        diag.code == EnvironmentDiagnosticCode::ProbeFailed
            && diag.values.iter().any(|val| val.name == "JAVA_HOME")
    }) {
        return JavaAvailability::Unavailable {
            message: diag.message.clone(),
        };
    }
    for name in [
        &snapshot.tool_names.sdkmanager,
        &snapshot.tool_names.avdmanager,
    ] {
        if let Some(tool) = snapshot.tools.iter().find(|tool| &tool.name == name) {
            if tool.state == ToolState::Available {
                return JavaAvailability::Available;
            }
            if let Some(reason) = tool.reasons.iter().find(|reason| {
                reason.code == ReasonCode::ToolNotReady
                    && (reason.message.contains("Java") || reason.message.contains("JAVA_HOME"))
            }) {
                return JavaAvailability::Unavailable {
                    message: reason.message.clone(),
                };
            }
        }
    }
    if snapshot
        .environment
        .iter()
        .any(|entry| entry.name == "JAVA_HOME")
    {
        return JavaAvailability::Available;
    }
    JavaAvailability::Unavailable {
        message: format!(
            "Java {MIN_CMDLINE_TOOLS_JAVA_MAJOR} or later (JAVA_HOME or `{}` on PATH) is not available",
            platform::java_executable_name()
        ),
    }
}

fn unavailable_android_tool(
    path: PathBuf,
    error: Error,
    host_platform: Platform,
    sdk_root: &Path,
    tool_names: &ToolNames,
) -> ToolStatus {
    let name = path.file_name().map_or_else(
        || tool_names.android.clone(),
        |name| name.to_string_lossy().into_owned(),
    );
    let fallback_remedies = crate::tool_remedies(
        &name,
        ReasonCode::ToolNotReady,
        host_platform,
        sdk_root,
        tool_names,
        Some(&path),
    );
    let reasons = if !error.reasons.is_empty() {
        error
            .reasons
            .into_iter()
            .map(|mut reason| {
                reason.remedies = fallback_remedies.clone();
                reason
            })
            .collect()
    } else {
        let message = if error.code == ErrorCode::PreconditionFailed {
            error.message.clone()
        } else {
            "Android CLI version could not be determined".into()
        };
        vec![Reason::with_remedies(
            ReasonCode::ToolNotReady,
            message,
            fallback_remedies,
        )]
    };
    ToolStatus {
        name,
        path: Some(path),
        version: Field::Unavailable,
        state: ToolState::Unavailable,
        source: Some(ToolSource::SearchPath),
        package: None,
        reasons,
        diagnostic: error.diagnostic.map(|diagnostic| *diagnostic),
    }
}

fn missing_tool(
    name: String,
    host_platform: Platform,
    sdk_root: &Path,
    tool_names: &ToolNames,
) -> ToolStatus {
    let remedies = crate::tool_remedies(
        &name,
        ReasonCode::ToolNotFound,
        host_platform,
        sdk_root,
        tool_names,
        None,
    );
    let message = format!("{name} was not found");
    ToolStatus {
        name,
        path: None,
        version: Field::Unavailable,
        state: ToolState::Missing,
        source: None,
        package: None,
        reasons: vec![Reason::with_remedies(
            ReasonCode::ToolNotFound,
            message,
            remedies,
        )],
        diagnostic: None,
    }
}

/// Rescans SDK tools and installed packages on disk without spawning subprocesses.
pub fn refresh_sdk_state(snapshot: &mut EnvironmentSnapshot) {
    let java_availability = java_availability_from_snapshot(snapshot);
    let scan = scan_sdk_with_java(
        &snapshot.paths.sdk_root,
        &snapshot.tool_names,
        snapshot.host.platform,
        &java_availability,
    );
    snapshot
        .tools
        .retain(|tool| tool.name == snapshot.tool_names.android);
    snapshot.tools.extend(scan.tools);
    snapshot.legacy_tools = scan.legacy_tools;
    snapshot.installed_packages = scan.packages;
}

/// Checks whether `package_id` has a readable `source.properties` file under `sdk_root`.
pub fn has_installed_package_on_disk(sdk_root: &Path, package_id: &PackageId) -> bool {
    let mut ignored = Vec::new();
    let props = sdk_root
        .join(package_id.render_slash())
        .join("source.properties");
    read_package(&props, &mut ignored)
        .is_some_and(|package| package.installed && &package.id == package_id)
}

#[cfg(test)]
fn scan_sdk(sdk_root: &Path, names: &model::ToolNames, host_platform: Platform) -> SdkScan {
    scan_sdk_with_java(sdk_root, names, host_platform, &JavaAvailability::Available)
}

fn scan_sdk_with_java(
    sdk_root: &Path,
    names: &model::ToolNames,
    host_platform: Platform,
    java: &JavaAvailability,
) -> SdkScan {
    let mut scan = SdkScan::default();
    let emulator_package = read_package(
        &sdk_root.join("emulator/source.properties"),
        &mut scan.diagnostics,
    );
    let platform_tools_package = read_package(
        &sdk_root.join("platform-tools/source.properties"),
        &mut scan.diagnostics,
    );

    scan.tools.push(sdk_tool(
        names.emulator.clone(),
        sdk_root.join("emulator").join(&names.emulator),
        emulator_package.clone(),
        host_platform,
        sdk_root,
        names,
        &mut scan.diagnostics,
    ));
    scan.tools.push(sdk_tool(
        names.adb.clone(),
        sdk_root.join("platform-tools").join(&names.adb),
        platform_tools_package.clone(),
        host_platform,
        sdk_root,
        names,
        &mut scan.diagnostics,
    ));

    let command_line_packages = command_line_tool_packages(sdk_root, &mut scan.diagnostics);
    for (name, executable) in [
        (&names.sdkmanager, names.sdkmanager.as_str()),
        (&names.avdmanager, names.avdmanager.as_str()),
    ] {
        let candidate = command_line_packages
            .iter()
            .filter_map(|(root, package)| {
                let executable = root.join("bin").join(executable);
                executable.is_file().then(|| (executable, package.clone()))
            })
            .max_by(|left, right| package_revision(&left.1).cmp(&package_revision(&right.1)));
        scan.tools.push(candidate.map_or_else(
            || missing_tool(name.clone(), host_platform, sdk_root, names),
            |(path, package)| {
                let mut status = sdk_tool(
                    name.clone(),
                    path,
                    Some(package),
                    host_platform,
                    sdk_root,
                    names,
                    &mut scan.diagnostics,
                );
                if status.state == ToolState::Available {
                    if let JavaAvailability::Unavailable { message } = java {
                        status.state = ToolState::Unavailable;
                        status.reasons = vec![Reason::with_remedies(
                            ReasonCode::ToolNotReady,
                            message.clone(),
                            crate::java_remedies(host_platform),
                        )];
                    }
                }
                status
            },
        ));
    }

    for name in [&names.sdkmanager, &names.avdmanager] {
        let path = sdk_root.join("tools/bin").join(name);
        if path.is_file() {
            let remedies = crate::tool_remedies(
                name,
                ReasonCode::ToolNotReady,
                host_platform,
                sdk_root,
                names,
                Some(&path),
            );
            scan.legacy_tools.push(ToolStatus {
                name: name.clone(),
                path: Some(path),
                version: Field::Unavailable,
                state: ToolState::ReportOnly,
                source: Some(ToolSource::LegacyToolsBin),
                package: None,
                reasons: vec![Reason::with_remedies(
                    ReasonCode::ToolNotReady,
                    "deprecated tools/bin executables are not used as implementations",
                    remedies,
                )],
                diagnostic: None,
            });
        }
    }

    scan.packages.extend(emulator_package);
    scan.packages.extend(platform_tools_package);
    scan.packages.extend(
        command_line_packages
            .into_iter()
            .map(|(_, package)| package),
    );
    collect_packages(
        &sdk_root.join("system-images"),
        6,
        &mut scan.packages,
        &mut scan.diagnostics,
    );
    collect_packages(
        &sdk_root.join("platforms"),
        3,
        &mut scan.packages,
        &mut scan.diagnostics,
    );
    collect_packages(
        &sdk_root.join("build-tools"),
        3,
        &mut scan.packages,
        &mut scan.diagnostics,
    );
    scan.packages.sort_by(|left, right| {
        left.id
            .render_semicolon()
            .cmp(&right.id.render_semicolon())
            .then_with(|| package_revision(left).cmp(&package_revision(right)))
    });
    let mut seen = BTreeSet::new();
    scan.packages.retain(|package| {
        seen.insert((
            package.id.render_semicolon(),
            package
                .revision
                .as_value()
                .map(|revision| format!("{revision:?}")),
        ))
    });
    scan
}

fn command_line_tool_packages(
    sdk_root: &Path,
    diagnostics: &mut Vec<EnvironmentDiagnostic>,
) -> Vec<(PathBuf, Package)> {
    let root = sdk_root.join("cmdline-tools");
    let Ok(entries) = fs::read_dir(&root) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .filter_map(|path| {
            read_package(&path.join("source.properties"), diagnostics)
                .map(|package| (path, package))
        })
        .collect()
}

fn sdk_tool(
    name: String,
    path: PathBuf,
    package: Option<Package>,
    host_platform: Platform,
    sdk_root: &Path,
    tool_names: &ToolNames,
    diagnostics: &mut Vec<EnvironmentDiagnostic>,
) -> ToolStatus {
    if !path.is_file() {
        return missing_tool(name, host_platform, sdk_root, tool_names);
    }
    let Some(package) = package else {
        diagnostics.push(EnvironmentDiagnostic {
            code: EnvironmentDiagnosticCode::ProbeFailed,
            message: format!("{} has no readable source.properties", path.display()),
            values: Vec::new(),
        });
        let remedies = crate::tool_remedies(
            &name,
            ReasonCode::ToolNotReady,
            host_platform,
            sdk_root,
            tool_names,
            Some(&path),
        );
        return ToolStatus {
            name,
            path: Some(path),
            version: Field::Unavailable,
            state: ToolState::Unavailable,
            source: Some(ToolSource::SdkPackage),
            package: None,
            reasons: vec![Reason::with_remedies(
                ReasonCode::ToolNotReady,
                "SDK package metadata is missing or invalid",
                remedies,
            )],
            diagnostic: None,
        };
    };
    let version = package.revision.clone();
    let state = if version.as_value().is_some() {
        ToolState::Available
    } else {
        ToolState::Unavailable
    };
    let reasons = if state == ToolState::Available {
        Vec::new()
    } else {
        let remedies = crate::tool_remedies(
            &name,
            ReasonCode::ToolNotReady,
            host_platform,
            sdk_root,
            tool_names,
            Some(&path),
        );
        vec![Reason::with_remedies(
            ReasonCode::ToolNotReady,
            "SDK package revision is missing or invalid",
            remedies,
        )]
    };
    ToolStatus {
        name,
        path: Some(path),
        version,
        state,
        source: Some(ToolSource::SdkPackage),
        package: Some(package),
        reasons,
        diagnostic: None,
    }
}

fn read_package(
    source_properties: &Path,
    diagnostics: &mut Vec<EnvironmentDiagnostic>,
) -> Option<Package> {
    let contents = match fs::read_to_string(source_properties) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            diagnostics.push(EnvironmentDiagnostic {
                code: EnvironmentDiagnosticCode::ProbeFailed,
                message: format!("cannot read {}: {error}", source_properties.display()),
                values: Vec::new(),
            });
            return None;
        }
    };
    let properties = contents
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect::<BTreeMap<_, _>>();
    let id = properties
        .get("Pkg.Path")
        .and_then(|path| package_id(path))
        .or_else(|| infer_package_id(source_properties));
    let Some(id) = id else {
        diagnostics.push(EnvironmentDiagnostic {
            code: EnvironmentDiagnosticCode::ProbeFailed,
            message: format!(
                "{} has no usable package identifier",
                source_properties.display()
            ),
            values: Vec::new(),
        });
        return None;
    };
    let revision = properties
        .get("Pkg.Revision")
        .and_then(|value| Revision::from_str(value).ok())
        .map_or(Field::Unavailable, Field::present);
    Some(Package {
        id,
        revision,
        installed: true,
    })
}

fn infer_package_id(source_properties: &Path) -> Option<PackageId> {
    let components = source_properties
        .parent()?
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .collect::<Vec<_>>();
    for marker in [
        "system-images",
        "platforms",
        "build-tools",
        "cmdline-tools",
        "emulator",
        "platform-tools",
    ] {
        if let Some(index) = components.iter().position(|component| *component == marker) {
            return package_id(&components[index..].join(";"));
        }
    }
    None
}

fn package_id(value: &str) -> Option<PackageId> {
    PackageId::parse(value).ok()
}

fn collect_packages(
    root: &Path,
    depth: usize,
    packages: &mut Vec<Package>,
    diagnostics: &mut Vec<EnvironmentDiagnostic>,
) {
    if depth == 0 {
        return;
    }
    if let Some(package) = read_package(&root.join("source.properties"), diagnostics) {
        packages.push(package);
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            collect_packages(&entry.path(), depth - 1, packages, diagnostics);
        }
    }
}

fn package_revision(package: &Package) -> Option<&Revision> {
    package.revision.as_value()
}

pub fn scan_incomplete_plans(
    data_root: &Path,
    diagnostics: &mut Vec<EnvironmentDiagnostic>,
) -> Vec<IncompletePlan> {
    let plans_dir = data_root.join("plans");
    let Ok(entries) = fs::read_dir(&plans_dir) else {
        return Vec::new();
    };
    let mut incomplete = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let contents = match fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) => {
                diagnostics.push(EnvironmentDiagnostic {
                    code: EnvironmentDiagnosticCode::ProbeFailed,
                    message: format!("cannot read plan journal {}: {error}", path.display()),
                    values: Vec::new(),
                });
                continue;
            }
        };
        let plan: IncompletePlan = match serde_json::from_str(&contents) {
            Ok(plan) => plan,
            Err(error) => {
                diagnostics.push(EnvironmentDiagnostic {
                    code: EnvironmentDiagnosticCode::ProbeFailed,
                    message: format!("invalid plan journal {}: {error}", path.display()),
                    values: Vec::new(),
                });
                continue;
            }
        };
        if plan.owner_pid != std::process::id()
            && matches!(platform::process_exists(plan.owner_pid), Ok(false))
        {
            diagnostics.push(EnvironmentDiagnostic {
                code: EnvironmentDiagnosticCode::IncompletePlan,
                message: format!(
                    "interrupted plan {} (operation {}) left by exited process {}",
                    plan.plan_id, plan.operation_id, plan.owner_pid
                ),
                values: vec![EnvironmentValue {
                    name: "operation_id".into(),
                    value: plan.operation_id.clone(),
                    source: ValueSource::PlatformDefault,
                }],
            });
            incomplete.push(plan);
        }
    }
    incomplete.sort_by(|left, right| left.operation_id.cmp(&right.operation_id));
    incomplete
}

fn error_diagnostic(message: &str, error: Error) -> EnvironmentDiagnostic {
    let mut values = Vec::new();
    if let Some(Diagnostic {
        command,
        stdout,
        stderr,
        exit_status,
    }) = error.diagnostic.map(|diagnostic| *diagnostic)
    {
        if let Some(command) = command {
            values.push(EnvironmentValue {
                name: "command".into(),
                value: command,
                source: ValueSource::AndroidCli,
            });
        }
        if let Some(stdout) = stdout {
            values.push(EnvironmentValue {
                name: "stdout".into(),
                value: stdout,
                source: ValueSource::AndroidCli,
            });
        }
        if let Some(stderr) = stderr {
            values.push(EnvironmentValue {
                name: "stderr".into(),
                value: stderr,
                source: ValueSource::AndroidCli,
            });
        }
        if let Some(status) = exit_status {
            values.push(EnvironmentValue {
                name: "exit_status".into(),
                value: status.to_string(),
                source: ValueSource::AndroidCli,
            });
        }
    }
    EnvironmentDiagnostic {
        code: EnvironmentDiagnosticCode::ProbeFailed,
        message: format!("{message}: {}", error.message),
        values,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::PackageKind;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP_DIR: AtomicU64 = AtomicU64::new(1);

    fn temp_root() -> PathBuf {
        std::env::temp_dir().join(format!(
            "{}env_discovery_{}_{}",
            model::test_avd_prefix(),
            std::process::id(),
            NEXT_TEMP_DIR.fetch_add(1, Ordering::Relaxed)
        ))
    }

    #[test]
    fn process_environment_overrides_login_shell_and_preserves_sources() {
        let process = BTreeMap::from([
            ("PATH".into(), "/process/bin".into()),
            ("ANDROID_HOME".into(), "/process/sdk".into()),
        ]);
        let login = BTreeMap::from([
            ("PATH".into(), "/login/bin".into()),
            ("ANDROID_HOME".into(), "/login/sdk".into()),
            ("ANDROID_AVD_HOME".into(), "/login/avd".into()),
        ]);
        let (merged, values, diagnostics) = merge_environment(&process, &login);
        let paths = std::env::split_paths(&merged["PATH"]).collect::<Vec<_>>();
        assert_eq!(paths[0], PathBuf::from("/process/bin"));
        assert!(paths.contains(&PathBuf::from("/login/bin")));
        assert_eq!(merged["ANDROID_AVD_HOME"], "/login/avd");
        assert!(values.iter().any(|value| {
            value.name == "ANDROID_AVD_HOME" && value.source == ValueSource::LoginShell
        }));
        assert!(diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == EnvironmentDiagnosticCode::SourceConflict));
    }

    #[test]
    fn sdk_root_precedence_and_conflicts_are_explicit() {
        let environment = BTreeMap::from([
            ("ANDROID_HOME".into(), "/environment/sdk".into()),
            ("ANDROID_SDK_ROOT".into(), "/deprecated/sdk".into()),
        ]);
        let values = [
            EnvironmentValue {
                name: "ANDROID_HOME".into(),
                value: "/environment/sdk".into(),
                source: ValueSource::LoginShell,
            },
            EnvironmentValue {
                name: "ANDROID_SDK_ROOT".into(),
                value: "/deprecated/sdk".into(),
                source: ValueSource::ProcessEnvironment,
            },
        ];
        let selection = select_sdk_root(
            Some(PathBuf::from("/caller/sdk")),
            &environment,
            &values,
            Some(PathBuf::from("/android/sdk")),
            PathBuf::from("/default/sdk"),
        );
        assert_eq!(selection.path, PathBuf::from("/caller/sdk"));
        assert_eq!(selection.source, ValueSource::CallerOverride);
        assert_eq!(selection.diagnostics.len(), 1);
        assert_eq!(selection.diagnostics[0].values.len(), 5);

        let selection = select_sdk_root(
            None,
            &environment,
            &values,
            None,
            PathBuf::from("/default/sdk"),
        );
        assert_eq!(selection.path, PathBuf::from("/environment/sdk"));
        assert_eq!(selection.source, ValueSource::LoginShell);
    }

    #[test]
    fn scans_sdk_packages_and_reports_legacy_tools_without_routing_them() {
        let root = temp_root();
        fs::create_dir_all(root.join("emulator")).unwrap();
        fs::create_dir_all(root.join("platform-tools")).unwrap();
        fs::create_dir_all(root.join("cmdline-tools/12.0/bin")).unwrap();
        fs::create_dir_all(root.join("system-images/android-36/google_apis/arm64-v8a")).unwrap();
        fs::create_dir_all(root.join("tools/bin")).unwrap();
        for path in [
            root.join("emulator/emulator"),
            root.join("platform-tools/adb"),
            root.join("cmdline-tools/12.0/bin/sdkmanager"),
            root.join("cmdline-tools/12.0/bin/avdmanager"),
            root.join("tools/bin/sdkmanager"),
        ] {
            fs::write(path, "").unwrap();
        }
        fs::write(
            root.join("emulator/source.properties"),
            "Pkg.Path=emulator\nPkg.Revision=37.1.11\n",
        )
        .unwrap();
        fs::write(
            root.join("platform-tools/source.properties"),
            "Pkg.Revision=37.0.1\n",
        )
        .unwrap();
        fs::write(
            root.join("cmdline-tools/12.0/source.properties"),
            "Pkg.Path=cmdline-tools;12.0\nPkg.Revision=12.0\n",
        )
        .unwrap();
        fs::write(
            root.join("system-images/android-36/google_apis/arm64-v8a/source.properties"),
            "Pkg.Revision=1\nSystemImage.Abi=arm64-v8a\n",
        )
        .unwrap();

        let scan = scan_sdk(
            &root,
            &model::ToolNames {
                android: "android".into(),
                adb: "adb".into(),
                emulator: "emulator".into(),
                sdkmanager: "sdkmanager".into(),
                avdmanager: "avdmanager".into(),
            },
            Platform::MacOs,
        );
        assert_eq!(
            scan.tools
                .iter()
                .filter(|tool| tool.state == ToolState::Available)
                .count(),
            4
        );
        assert_eq!(scan.legacy_tools.len(), 1);
        assert_eq!(scan.legacy_tools[0].state, ToolState::ReportOnly);
        assert!(scan
            .packages
            .iter()
            .any(|package| package.id.kind == PackageKind::SystemImage));

        let scan_without_java = scan_sdk_with_java(
            &root,
            &model::ToolNames {
                android: "android".into(),
                adb: "adb".into(),
                emulator: "emulator".into(),
                sdkmanager: "sdkmanager".into(),
                avdmanager: "avdmanager".into(),
            },
            Platform::MacOs,
            &JavaAvailability::Unavailable {
                message: "Java 17 or later was not found".into(),
            },
        );
        for name in ["emulator", "adb"] {
            assert_eq!(
                scan_without_java
                    .tools
                    .iter()
                    .find(|tool| tool.name == name)
                    .unwrap()
                    .state,
                ToolState::Available
            );
        }
        for name in ["sdkmanager", "avdmanager"] {
            let status = scan_without_java
                .tools
                .iter()
                .find(|tool| tool.name == name)
                .unwrap();
            assert_eq!(status.state, ToolState::Unavailable);
            assert_eq!(status.reasons[0].code, ReasonCode::ToolNotReady);
            assert!(!status.reasons[0].remedies.is_empty());
        }

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn parses_java_properties_and_version_banners() {
        let jdk17 = process::Output {
            status: Some(0),
            stdout: String::new(),
            stderr: "Property settings:\n    java.home = /opt/java/openjdk\n    java.specification.version = 17\n    java.version = 17.0.16\n\nopenjdk version \"17.0.16\" 2025-07-15\n".into(),
        };
        let (major, version, home) = parse_java_probe(&jdk17).unwrap();
        assert_eq!(major, 17);
        assert_eq!(version, "17.0.16");
        assert_eq!(home, Some(PathBuf::from("/opt/java/openjdk")));

        let jdk8 = process::Output {
            status: Some(0),
            stdout: String::new(),
            stderr: "java version \"1.8.0_392\"\n".into(),
        };
        let (major8, _, _) = parse_java_probe(&jdk8).unwrap();
        assert_eq!(major8, 8);
    }

    #[test]
    fn preserves_java_probe_failure_diagnostics_across_sdk_refresh() {
        let root = temp_root();
        let mut snapshot = EnvironmentSnapshot {
            host: model::Host {
                platform: Platform::MacOs,
                architecture: model::CpuArchitecture::Arm64,
                android_abi: Field::present("arm64-v8a".into()),
                supported: true,
            },
            paths: model::PlatformPaths {
                sdk_root: root.clone(),
                user_root: root.join("user"),
                avd_root: root.join("user/avd"),
                runtime_root: root.join("runtime"),
                data_root: root.join("data"),
            },
            sdk_root_source: ValueSource::CallerOverride,
            environment: vec![EnvironmentValue {
                name: "JAVA_HOME".into(),
                value: "/broken/java".into(),
                source: ValueSource::ProcessEnvironment,
            }],
            tool_names: model::ToolNames {
                android: "android".into(),
                adb: "adb".into(),
                emulator: "emulator".into(),
                sdkmanager: "sdkmanager".into(),
                avdmanager: "avdmanager".into(),
            },
            tools: Vec::new(),
            legacy_tools: Vec::new(),
            installed_packages: Vec::new(),
            incomplete_plans: Vec::new(),
            diagnostics: vec![EnvironmentDiagnostic {
                code: EnvironmentDiagnosticCode::ProbeFailed,
                message: "cmdline-tools requires Java 17 or later, but JAVA_HOME has Java 1.8.0"
                    .into(),
                values: vec![EnvironmentValue {
                    name: "JAVA_HOME".into(),
                    value: "/broken/java".into(),
                    source: ValueSource::ProcessEnvironment,
                }],
            }],
        };

        assert_eq!(drivers::ToolEnvironment::from(&snapshot).java_home, None);

        fs::create_dir_all(root.join("cmdline-tools/23.0/bin")).unwrap();
        fs::write(root.join("cmdline-tools/23.0/bin/sdkmanager"), "").unwrap();
        fs::write(
            root.join("cmdline-tools/23.0/source.properties"),
            "Pkg.Path=cmdline-tools;23.0\nPkg.Revision=23.0\n",
        )
        .unwrap();

        refresh_sdk_state(&mut snapshot);
        let sdkmanager = snapshot
            .tools
            .iter()
            .find(|tool| tool.name == "sdkmanager")
            .unwrap();
        assert_eq!(sdkmanager.state, ToolState::Unavailable);
        assert!(sdkmanager.reasons[0].message.contains("Java 1.8.0"));

        fs::remove_dir_all(root).unwrap();
    }
}
