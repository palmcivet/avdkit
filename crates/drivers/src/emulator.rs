use model::{AvdId, Error};
use process::Output;

use crate::{unrecognized, NormalizedOutput};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchFailureKind {
    LockConflict,
    AccelerationUnavailable,
    GpuInitializationFailed,
    InvalidArguments,
    InsufficientDiskSpace,
    BrokenSystemImage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchFailureMatch {
    pub kind: LaunchFailureKind,
    pub matched_line: String,
}

pub fn classify_launch_failure(stdout: &str, stderr: &str) -> Option<LaunchFailureMatch> {
    for line in stderr
        .split(['\r', '\n'])
        .chain(stdout.split(['\r', '\n']))
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        if let Some(kind) = classify_line(line) {
            return Some(LaunchFailureMatch {
                kind,
                matched_line: line.to_owned(),
            });
        }
    }
    None
}

fn has_failure_signal(lower: &str) -> bool {
    lower.contains("permission denied")
        || lower.contains("no such file")
        || lower.contains("cannot")
        || lower.contains("could not")
        || lower.contains("failed")
        || lower.contains("failure")
        || lower.contains("unavailable")
        || lower.contains("error")
        || lower.contains("denied")
        || lower.contains("unable")
        || lower.contains("not supported")
        || lower.contains("disabled")
        || lower.contains("locked")
        || lower.contains("in use")
}

fn classify_line(line: &str) -> Option<LaunchFailureKind> {
    let lower = line.to_ascii_lowercase();
    if lower.contains("invalid command-line parameter")
        || lower.contains("unknown option")
        || lower.contains("ambiguous option")
        || lower.contains("missing argument for option")
    {
        Some(LaunchFailureKind::InvalidArguments)
    } else if lower.contains("running multiple emulators with the same avd")
        || lower.contains("another emulator instance running with the current avd")
        || lower.contains("another emulator instance is already running")
        || lower.contains("waiting for another emulator")
        || lower.contains("is locked by another")
        || ((lower.contains("multiinstance.lock") || lower.contains("hardware-qemu.ini.lock"))
            && has_failure_signal(&lower))
    {
        Some(LaunchFailureKind::LockConflict)
    } else if lower.contains("not enough disk space")
        || lower.contains("no space left on device")
        || lower.contains("insufficient disk space")
        || lower.contains("disk space to run avd")
    {
        Some(LaunchFailureKind::InsufficientDiskSpace)
    } else if lower.contains("cannot find avd system path")
        || lower.contains("broken avd system path")
    {
        Some(LaunchFailureKind::BrokenSystemImage)
    } else if lower.contains("kvm: injection failed")
        || lower.contains("failed to initialize kvm")
        || lower.contains("kvm is required")
        || lower.contains("kvm_init_vcpu")
        || lower.contains("failed to initialize hvf")
        || lower.contains("hvf error")
        || lower.contains("haxm is not working")
        || lower.contains("requires hardware acceleration")
        || lower.contains("virtualization is not supported")
        || ((lower.contains("/dev/kvm") || lower.contains("hypervisor.framework"))
            && has_failure_signal(&lower))
        || (lower.contains("cpu acceleration status:")
            && (lower.contains("not")
                || lower.contains("disabled")
                || lower.contains("unavailable")
                || lower.contains("permission")))
    {
        Some(LaunchFailureKind::AccelerationUnavailable)
    } else if lower.contains("failed to initialize backend egl display")
        || lower.contains("failed to create vulkan instance")
        || lower.contains("failed to initialize vulkan")
        || lower.contains("could not initialize emulated framebuffer")
        || lower.contains("opengles emulation failed")
        || lower.contains("gpu driver issue")
        || (lower.contains("emuglconfig_init") && has_failure_signal(&lower))
        || (lower.contains("failed to create context")
            && (lower.contains("egl")
                || lower.contains("gles")
                || lower.contains("gl")
                || lower.contains("gpu")))
        || (lower.contains("gfxstream")
            && (lower.contains("fatal") || lower.contains("failed") || lower.contains("abort")))
    {
        Some(LaunchFailureKind::GpuInitializationFailed)
    } else {
        None
    }
}

pub fn parse_avd_ids(output: &Output) -> Result<Vec<AvdId>, Error> {
    let normalized = NormalizedOutput::from(output);
    if normalized.status != Some(0) {
        return Err(unrecognized(output, "emulator failed to list AVDs"));
    }

    normalized
        .stdout
        .iter()
        .filter(|line| looks_like_avd_id(line))
        .map(|line| {
            AvdId::new(line.clone())
                .map_err(|_| unrecognized(output, "emulator returned an invalid AVD identifier"))
        })
        .collect()
}

fn looks_like_avd_id(line: &str) -> bool {
    !line.is_empty()
        && !line.chars().any(char::is_whitespace)
        && !line.starts_with("INFO")
        && !line.starts_with("WARNING")
        && !line.starts_with("ERROR")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::Fixture;

    #[test]
    fn replays_recorded_avd_names() {
        let output = Fixture::load(include_str!(
            "../../../fixtures/macos-arm64/emulator/37.1.11/list-avds.json"
        ))
        .output();
        let ids = parse_avd_ids(&output).unwrap();
        assert_eq!(ids.len(), 1);
        assert_eq!(ids[0].as_str(), "avdkit_test_fixture");
    }

    #[test]
    fn filters_emulator_log_lines_from_avd_names() {
        let name = format!("{}phone", model::test_avd_prefix());
        let output = Output {
            status: Some(0),
            stdout: format!("INFO | emulator startup\n{name}\n"),
            stderr: String::new(),
        };
        assert_eq!(parse_avd_ids(&output).unwrap().len(), 1);
    }

    #[test]
    fn accepts_an_empty_avd_list() {
        let output = Output {
            status: Some(0),
            stdout: String::new(),
            stderr: String::new(),
        };
        assert!(parse_avd_ids(&output).unwrap().is_empty());
    }

    #[test]
    fn classifies_known_emulator_launch_failure_signatures() {
        assert_eq!(
            classify_launch_failure(
                "",
                "ERROR   | Running multiple emulators with the same AVD is an experimental feature."
            )
            .unwrap()
            .kind,
            LaunchFailureKind::LockConflict
        );
        assert_eq!(
            classify_launch_failure("emulator: ERROR: unknown option: -bad-flag\n", "")
                .unwrap()
                .kind,
            LaunchFailureKind::InvalidArguments
        );
        assert_eq!(
            classify_launch_failure("", "qemu-system-aarch64: /dev/kvm: Permission denied")
                .unwrap()
                .kind,
            LaunchFailureKind::AccelerationUnavailable
        );
        assert_eq!(
            classify_launch_failure("", "ERROR   | Failed to initialize backend EGL display")
                .unwrap()
                .kind,
            LaunchFailureKind::GpuInitializationFailed
        );
        assert_eq!(
            classify_launch_failure("", "ERROR   | Not enough disk space to run AVD 'phone'.")
                .unwrap()
                .kind,
            LaunchFailureKind::InsufficientDiskSpace
        );
        assert_eq!(
            classify_launch_failure(
                "",
                "PANIC: Broken AVD system path. Check your ANDROID_SDK_ROOT"
            )
            .unwrap()
            .kind,
            LaunchFailureKind::BrokenSystemImage
        );
        assert!(classify_launch_failure(
            "INFO    | Android emulator version 37.1.11\n\
             INFO    | Hypervisor.Framework is enabled\n\
             VERBOSE | emuglConfig_init: blacklisting=0, has_guest_renderer=1\n\
             VERBOSE | acquiring multiinstance.lock\n",
            "WARNING | unexpected system image feature string\n\
             INFO    | opening /dev/kvm succeeded\n"
        )
        .is_none());
    }
}
