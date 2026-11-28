use std::{path::PathBuf, str::FromStr};

use model::{
    Error, ErrorCode, Field, Package, PackageId, ProfileId, Reason, ReasonCode, Remedy, Revision,
};
use process::Output;

use crate::{error_with_diagnostic, unrecognized, NormalizedOutput};

fn stdout_lines(normalized: &NormalizedOutput) -> Vec<&str> {
    normalized
        .stdout
        .iter()
        .map(String::as_str)
        .filter(|line| !is_android_noise_line(line))
        .collect()
}

fn is_android_noise_line(line: &str) -> bool {
    line.starts_with("Warning:")
        || line.starts_with("A new version of Android CLI is available")
        || line.starts_with("To update Android CLI")
}

pub fn parse_version(output: &Output) -> Result<Revision, Error> {
    let normalized = NormalizedOutput::from(output);
    reject_known_error(output, &normalized)?;
    if normalized.status != Some(0) {
        return Err(unrecognized(output, "Android CLI version command failed"));
    }
    let lines = stdout_lines(&normalized);
    let Some(version) = lines.first() else {
        return Err(unrecognized(output, "Android CLI version is missing"));
    };
    if lines.len() != 1 {
        return Err(unrecognized(
            output,
            "Android CLI version output has unexpected lines",
        ));
    }
    Revision::from_str(version).map_err(|_| unrecognized(output, "Android CLI version is invalid"))
}

pub fn parse_sdk_root(output: &Output) -> Result<PathBuf, Error> {
    let normalized = NormalizedOutput::from(output);
    reject_known_error(output, &normalized)?;
    let lines = stdout_lines(&normalized);
    if normalized.status != Some(0) || lines.len() != 1 {
        return Err(unrecognized(
            output,
            "Android CLI SDK root output is invalid",
        ));
    }
    let path = PathBuf::from(lines[0]);
    if !path.is_absolute() {
        return Err(unrecognized(output, "Android CLI SDK root is not absolute"));
    }
    Ok(path)
}

pub fn parse_profiles(output: &Output) -> Result<Vec<ProfileId>, Error> {
    let normalized = NormalizedOutput::from(output);
    reject_known_error(output, &normalized)?;
    let lines = stdout_lines(&normalized);
    if normalized.status != Some(0) || lines.is_empty() {
        return Err(unrecognized(output, "Android CLI profile list is missing"));
    }
    lines
        .into_iter()
        .map(|line| {
            if line.chars().any(char::is_whitespace) {
                return Err(unrecognized(
                    output,
                    "Android CLI profile identifier is invalid",
                ));
            }
            ProfileId::new(line.to_owned())
                .map_err(|_| unrecognized(output, "Android CLI profile identifier is invalid"))
        })
        .collect()
}

pub fn parse_sdk_list(output: &Output) -> Result<Vec<Package>, Error> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        None,
        Installed,
        Available,
    }

    let normalized = NormalizedOutput::from(output);
    reject_known_error(output, &normalized)?;
    if normalized.status != Some(0) {
        return Err(unrecognized(output, "Android CLI sdk list command failed"));
    }

    let mut section = Section::None;
    let mut saw_available_section = false;
    let mut available = Vec::new();

    for line in stdout_lines(&normalized) {
        if line == "Installed packages:" {
            section = Section::Installed;
            continue;
        }
        if line == "Available packages:" {
            section = Section::Available;
            saw_available_section = true;
            continue;
        }
        if line.starts_with("(no installed packages") || line.starts_with("(no available packages")
        {
            continue;
        }
        match section {
            Section::None => {
                return Err(unrecognized(
                    output,
                    "Android CLI sdk list output has unexpected header",
                ));
            }
            Section::Installed => {
                let _ = parse_sdk_list_line(output, line, true)?;
            }
            Section::Available => {
                available.push(parse_sdk_list_line(output, line, false)?);
            }
        }
    }

    if !saw_available_section {
        return Err(unrecognized(
            output,
            "Android CLI sdk list output is missing available packages section",
        ));
    }

    Ok(available)
}

fn parse_sdk_list_line(output: &Output, line: &str, installed: bool) -> Result<Package, Error> {
    let mut tokens = line.split_whitespace();
    let Some(path_token) = tokens.next() else {
        return Err(unrecognized(output, "Android CLI sdk list line is empty"));
    };
    let Some(version_token) = tokens.next() else {
        return Err(unrecognized(
            output,
            "Android CLI sdk list line is missing version",
        ));
    };
    let id = PackageId::parse(path_token)
        .map_err(|_| unrecognized(output, "Android CLI package identifier is invalid"))?;
    let revision = if version_token.eq_ignore_ascii_case("unknown") {
        Field::Unavailable
    } else {
        let rev = Revision::from_str(version_token)
            .map_err(|_| unrecognized(output, "Android CLI package revision is invalid"))?;
        Field::present(rev)
    };
    Ok(Package {
        id,
        revision,
        installed,
    })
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum KnownAndroidError {
    FirstRunIncomplete,
    AvdNotFound,
    AvdAlreadyExists,
    PackageNotFound,
    RemoteIndexUnavailable,
    DowngradeRequiresForce,
    ChecksumFailed,
}

impl KnownAndroidError {
    fn code_and_message(self) -> (ErrorCode, &'static str) {
        match self {
            Self::FirstRunIncomplete => (
                ErrorCode::PreconditionFailed,
                "Android CLI first-run setup is incomplete",
            ),
            Self::AvdNotFound => (
                ErrorCode::PreconditionFailed,
                "Android virtual device does not exist",
            ),
            Self::AvdAlreadyExists => (
                ErrorCode::NameConflict,
                "Android virtual device already exists",
            ),
            Self::PackageNotFound => (ErrorCode::PackageNotFound, "Android SDK package not found"),
            Self::RemoteIndexUnavailable => (
                ErrorCode::PreconditionFailed,
                "Android SDK remote repository index is unavailable",
            ),
            Self::DowngradeRequiresForce => (
                ErrorCode::PreconditionFailed,
                "Android SDK package update requires --force to downgrade",
            ),
            Self::ChecksumFailed => (
                ErrorCode::Internal,
                "Android SDK package checksum verification failed",
            ),
        }
    }
}

fn reject_known_error(output: &Output, normalized: &NormalizedOutput) -> Result<(), Error> {
    for line in normalized.lines() {
        let lowercase = line.to_ascii_lowercase();
        let known = if lowercase.contains("terms of service")
            || lowercase.contains("first-run")
            || lowercase.contains("first run")
        {
            Some(KnownAndroidError::FirstRunIncomplete)
        } else if line.contains("doesn't exist") {
            Some(KnownAndroidError::AvdNotFound)
        } else if line.contains("already exists") {
            Some(KnownAndroidError::AvdAlreadyExists)
        } else if (line.starts_with("Package ") && line.ends_with(" not found."))
            || line == "None of the specified packages were found."
        {
            Some(KnownAndroidError::PackageNotFound)
        } else if line.contains("No remote reference found") {
            Some(KnownAndroidError::RemoteIndexUnavailable)
        } else if line.contains("The requested update includes a downgrade") {
            Some(KnownAndroidError::DowngradeRequiresForce)
        } else if line.starts_with("Checksum verification failed") {
            Some(KnownAndroidError::ChecksumFailed)
        } else {
            None
        };
        if let Some(kind) = known {
            let (code, message) = kind.code_and_message();
            let mut error = error_with_diagnostic(output, code, message);
            if kind == KnownAndroidError::FirstRunIncomplete {
                error.reasons = vec![Reason::with_remedies(
                    ReasonCode::ToolNotReady,
                    message,
                    vec![Remedy::manual(
                        "run Android CLI once in a terminal to complete first-run setup and accept its Terms of Service",
                        Some("android --version".into()),
                    )],
                )];
            }
            return Err(error);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::Fixture;

    #[test]
    fn replays_recorded_version_output() {
        let output = Fixture::load(include_str!(
            "../../../fixtures/macos-arm64/android/1.0.15985488/version.json"
        ))
        .output();
        assert_eq!(parse_version(&output).unwrap().components, [1, 0, 15985488]);
    }

    #[test]
    fn replays_recorded_profile_output() {
        let output = Fixture::load(include_str!(
            "../../../fixtures/macos-arm64/android/1.0.15985488/profiles.json"
        ))
        .output();
        let profiles = parse_profiles(&output).unwrap();
        assert_eq!(profiles.len(), 6);
        assert_eq!(profiles[2].as_str(), "medium_phone");
    }

    #[test]
    fn classifies_recorded_errors_even_when_exit_status_is_zero() {
        let output = Fixture::load(include_str!(
            "../../../fixtures/macos-arm64/android/1.0.15985488/missing-package.json"
        ))
        .output();
        assert_eq!(
            check_known_errors(&output).unwrap_err().code,
            ErrorCode::PackageNotFound
        );
    }

    #[test]
    fn unknown_output_is_not_treated_as_successful_parsed_data() {
        let output = Output {
            status: Some(0),
            stdout: "not a version\n".into(),
            stderr: String::new(),
        };
        assert_eq!(
            parse_version(&output).unwrap_err().code,
            ErrorCode::ToolOutputUnrecognized
        );
    }

    #[test]
    fn parses_an_absolute_sdk_root() {
        let output = Output {
            status: Some(0),
            stdout: "/opt/android-sdk\n".into(),
            stderr: String::new(),
        };
        assert_eq!(
            parse_sdk_root(&output).unwrap(),
            PathBuf::from("/opt/android-sdk")
        );
    }

    #[test]
    fn recognizes_incomplete_first_run_setup() {
        let output = Output {
            status: Some(0),
            stdout: "Android CLI Terms of Service must be accepted\n".into(),
            stderr: String::new(),
        };
        let error = parse_version(&output).unwrap_err();
        assert_eq!(error.code, ErrorCode::PreconditionFailed);
        assert_eq!(error.reasons.len(), 1);
        assert_eq!(error.reasons[0].code, ReasonCode::ToolNotReady);
        assert_eq!(error.reasons[0].remedies.len(), 1);
        assert_eq!(error.reasons[0].remedies[0].kind, model::RemedyKind::Manual);
    }

    #[test]
    fn replays_recorded_sdk_list_output() {
        let output = Fixture::load(include_str!(
            "../../../fixtures/macos-arm64/android/1.0.15985488/sdk-list-all.json"
        ))
        .output();
        let packages = parse_sdk_list(&output).unwrap();
        assert_eq!(packages.len(), 8);
        assert!(packages.iter().all(|package| !package.installed));
        let image = packages
            .iter()
            .find(|pkg| pkg.id.render_slash() == "system-images/android-36/google_apis/arm64-v8a")
            .unwrap();
        assert_eq!(image.revision.as_value().unwrap().components, [7]);
    }

    #[test]
    fn rejects_sdk_list_without_available_section() {
        let output = Output {
            status: Some(0),
            stdout: "Installed packages:\n  emulator  37.1.11  Android Emulator\n".into(),
            stderr: String::new(),
        };
        assert_eq!(
            parse_sdk_list(&output).unwrap_err().code,
            ErrorCode::ToolOutputUnrecognized
        );
    }
}
