use model::{Diagnostic, Error, ErrorCode, Field, Profile, ProfileId, Reason, ReasonCode, Remedy};
use process::Output;

use crate::NormalizedOutput;

pub fn parse_devices(output: &Output) -> Result<Vec<Profile>, Error> {
    let normalized = NormalizedOutput::from(output);
    reject_known_error(output, &normalized)?;
    if normalized.status != Some(0) {
        return Err(unrecognized(
            output,
            "avdmanager list device command failed",
        ));
    }

    let lines = normalized
        .stdout
        .iter()
        .map(String::as_str)
        .filter(|line| !is_progress_line(line))
        .collect::<Vec<_>>();
    if lines.is_empty() {
        return Err(unrecognized(output, "avdmanager device list is empty"));
    }

    if let Some(header_index) = lines
        .iter()
        .position(|line| line.eq_ignore_ascii_case("available devices definitions:"))
    {
        return parse_verbose_devices(output, &lines[header_index + 1..]);
    }

    let ids = parse_compact_lines(output, &lines)?;
    Ok(ids
        .into_iter()
        .map(|id| Profile {
            id,
            display_name: Field::Unavailable,
        })
        .collect())
}

pub fn parse_compact_devices(output: &Output) -> Result<Vec<ProfileId>, Error> {
    let normalized = NormalizedOutput::from(output);
    reject_known_error(output, &normalized)?;
    if normalized.status != Some(0) {
        return Err(unrecognized(
            output,
            "avdmanager compact list device command failed",
        ));
    }
    let lines = normalized
        .stdout
        .iter()
        .map(String::as_str)
        .filter(|line| !is_progress_line(line))
        .collect::<Vec<_>>();
    parse_compact_lines(output, &lines)
}

pub fn check_known_errors(output: &Output) -> Result<(), Error> {
    let normalized = NormalizedOutput::from(output);
    reject_known_error(output, &normalized)
}

pub fn require_success(output: &Output, action: &str) -> Result<(), Error> {
    check_known_errors(output)?;
    if output.status == Some(0) {
        Ok(())
    } else {
        Err(unrecognized(output, action))
    }
}

fn parse_verbose_devices(output: &Output, lines: &[&str]) -> Result<Vec<Profile>, Error> {
    let mut profiles = Vec::new();
    let mut current_id: Option<ProfileId> = None;
    let mut current_name: Option<String> = None;

    let flush = |profiles: &mut Vec<Profile>,
                 current_id: &mut Option<ProfileId>,
                 current_name: &mut Option<String>| {
        if let Some(id) = current_id.take() {
            let display_name = current_name
                .take()
                .filter(|name| !name.is_empty())
                .map_or(Field::Unavailable, Field::present);
            profiles.push(Profile { id, display_name });
        }
    };

    for line in lines {
        if line.chars().all(|ch| ch == '-') {
            flush(&mut profiles, &mut current_id, &mut current_name);
            continue;
        }
        if let Some(rest) = line.strip_prefix("id:") {
            flush(&mut profiles, &mut current_id, &mut current_name);
            let id_str = parse_quoted_id(rest).ok_or_else(|| {
                unrecognized(output, "avdmanager device entry is missing quoted id")
            })?;
            let id = ProfileId::new(id_str)
                .map_err(|_| unrecognized(output, "avdmanager device identifier is invalid"))?;
            current_id = Some(id);
            continue;
        }
        if let Some(name) = line.strip_prefix("Name:") {
            if current_id.is_none() {
                return Err(unrecognized(
                    output,
                    "avdmanager device Name appeared before id",
                ));
            }
            current_name = Some(name.trim().to_owned());
        }
    }
    flush(&mut profiles, &mut current_id, &mut current_name);

    if profiles.is_empty() {
        return Err(unrecognized(
            output,
            "avdmanager device list contained no device definitions",
        ));
    }
    Ok(profiles)
}

fn parse_quoted_id(rest: &str) -> Option<&str> {
    let start = rest.find('"')? + 1;
    let end = rest.rfind('"')?;
    (end >= start).then(|| &rest[start..end])
}

fn parse_compact_lines(output: &Output, lines: &[&str]) -> Result<Vec<ProfileId>, Error> {
    if lines.is_empty() {
        return Err(unrecognized(
            output,
            "avdmanager compact device list is empty",
        ));
    }
    lines
        .iter()
        .map(|line| {
            if is_unrecognized_compact_line(line) {
                return Err(unrecognized(
                    output,
                    "avdmanager compact device output has unexpected line",
                ));
            }
            ProfileId::new((*line).to_owned())
                .map_err(|_| unrecognized(output, "avdmanager device identifier is invalid"))
        })
        .collect()
}

fn is_unrecognized_compact_line(line: &str) -> bool {
    line.is_empty()
        || line.contains(':')
        || line.starts_with('-')
        || line.starts_with("Usage")
        || line.starts_with("Valid actions")
        || line.starts_with("Action ")
        || line.starts_with("Error")
}

fn is_progress_line(line: &str) -> bool {
    line.starts_with("Loading local repository")
        || line.starts_with("Loading package information")
        || crate::sdkmanager::parse_progress_ratio(line).is_some()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum KnownAvdManagerError {
    JavaNotReady,
    AvdAlreadyExists,
    AvdNotFound,
    PackageNotFound,
    DeviceProfileNotFound,
    EmulatorPackageMissing,
    HardwarePropertiesUnreadable,
}

impl KnownAvdManagerError {
    fn code_and_message(self) -> (ErrorCode, &'static str) {
        match self {
            Self::JavaNotReady => (
                ErrorCode::PreconditionFailed,
                "Java 17 or later is required to run avdmanager",
            ),
            Self::AvdAlreadyExists => (
                ErrorCode::NameConflict,
                "Android virtual device already exists",
            ),
            Self::AvdNotFound => (
                ErrorCode::PreconditionFailed,
                "Android virtual device does not exist",
            ),
            Self::PackageNotFound => (
                ErrorCode::PackageNotFound,
                "Android SDK system image package not found",
            ),
            Self::DeviceProfileNotFound => (
                ErrorCode::PreconditionFailed,
                "Android device profile does not exist",
            ),
            Self::EmulatorPackageMissing => (
                ErrorCode::PreconditionFailed,
                "required SDK package emulator is not installed",
            ),
            Self::HardwarePropertiesUnreadable => (
                ErrorCode::PreconditionFailed,
                "Android SDK emulator hardware-properties.ini could not be read",
            ),
        }
    }
}

fn reject_known_error(output: &Output, normalized: &NormalizedOutput) -> Result<(), Error> {
    for line in normalized.lines() {
        let lower = line.to_ascii_lowercase();
        let known = if lower.contains("java_home is set to an invalid directory")
            || lower.contains("java_home is not set and no 'java' command could be found")
            || lower.contains("this tool requires jdk")
            || lower.contains("unable to locate a java runtime")
        {
            Some(KnownAvdManagerError::JavaNotReady)
        } else if line.contains("already exists") {
            Some(KnownAvdManagerError::AvdAlreadyExists)
        } else if line.contains("There is no Android Virtual Device named")
            || line.contains("doesn't exist")
        {
            Some(KnownAvdManagerError::AvdNotFound)
        } else if line.contains("Package path is not valid")
            || line.contains("contains no system images")
        {
            Some(KnownAvdManagerError::PackageNotFound)
        } else if line.contains("No device found matching --device") {
            Some(KnownAvdManagerError::DeviceProfileNotFound)
        } else if line.contains("\"emulator\" package must be installed") {
            Some(KnownAvdManagerError::EmulatorPackageMissing)
        } else if line.contains("\"hardware-properties.ini\" could not be read") {
            Some(KnownAvdManagerError::HardwarePropertiesUnreadable)
        } else {
            None
        };
        if let Some(kind) = known {
            let (code, message) = kind.code_and_message();
            let mut error = error_with_diagnostic(output, code, message);
            if kind == KnownAvdManagerError::JavaNotReady {
                error.reasons = vec![Reason::with_remedies(
                    ReasonCode::ToolNotReady,
                    message,
                    vec![Remedy::manual(
                        "install Java 17 or later and configure JAVA_HOME",
                        None,
                    )],
                )];
            }
            return Err(error);
        }
    }
    Ok(())
}

fn unrecognized(output: &Output, message: &str) -> Error {
    error_with_diagnostic(output, ErrorCode::ToolOutputUnrecognized, message)
}

fn error_with_diagnostic(output: &Output, code: ErrorCode, message: &str) -> Error {
    let mut error = Error::new(code, message);
    error.diagnostic = Some(Box::new(Diagnostic {
        command: None,
        stdout: Some(output.stdout.clone()),
        stderr: Some(output.stderr.clone()),
        exit_status: output.status,
    }));
    error
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::Fixture;

    #[test]
    fn replays_recorded_device_definitions_with_display_names() {
        let output = Fixture::load(include_str!(
            "../../../fixtures/linux-arm64/avdmanager/23.0/list-device.json"
        ))
        .output();
        let profiles = parse_devices(&output).unwrap();
        assert_eq!(profiles.len(), 8);
        let pixel = profiles
            .iter()
            .find(|profile| profile.id.as_str() == "pixel_9")
            .unwrap();
        assert_eq!(
            pixel.display_name.as_value().map(String::as_str),
            Some("Pixel 9")
        );
        let medium = profiles
            .iter()
            .find(|profile| profile.id.as_str() == "medium_phone")
            .unwrap();
        assert_eq!(
            medium.display_name.as_value().map(String::as_str),
            Some("Medium Phone")
        );
    }

    #[test]
    fn replays_recorded_compact_device_list() {
        let output = Fixture::load(include_str!(
            "../../../fixtures/linux-arm64/avdmanager/23.0/list-device-compact.json"
        ))
        .output();
        let compact = parse_compact_devices(&output).unwrap();
        assert_eq!(compact.len(), 8);
        assert!(compact.iter().any(|id| id.as_str() == "Galaxy Nexus"));

        let profiles = parse_devices(&output).unwrap();
        assert_eq!(profiles.len(), 8);
        assert!(profiles
            .iter()
            .all(|profile| profile.display_name.as_value().is_none()));
    }

    #[test]
    fn replays_recorded_create_and_delete_outcomes() {
        let created = Fixture::load(include_str!(
            "../../../fixtures/linux-arm64/avdmanager/23.0/create-avd.json"
        ))
        .output();
        require_success(&created, "create avd").unwrap();

        let conflict = Fixture::load(include_str!(
            "../../../fixtures/linux-arm64/avdmanager/23.0/create-conflict.json"
        ))
        .output();
        assert_eq!(
            require_success(&conflict, "create avd").unwrap_err().code,
            ErrorCode::NameConflict
        );

        let missing_pkg = Fixture::load(include_str!(
            "../../../fixtures/linux-arm64/avdmanager/23.0/create-invalid-package.json"
        ))
        .output();
        assert_eq!(
            require_success(&missing_pkg, "create avd")
                .unwrap_err()
                .code,
            ErrorCode::PackageNotFound
        );

        let deleted = Fixture::load(include_str!(
            "../../../fixtures/linux-arm64/avdmanager/23.0/delete-avd.json"
        ))
        .output();
        require_success(&deleted, "delete avd").unwrap();

        let delete_missing = Fixture::load(include_str!(
            "../../../fixtures/linux-arm64/avdmanager/23.0/delete-missing.json"
        ))
        .output();
        assert_eq!(
            require_success(&delete_missing, "delete avd")
                .unwrap_err()
                .code,
            ErrorCode::PreconditionFailed
        );
    }
}
