use std::str::FromStr;

use model::{Error, ErrorCode, Field, Package, PackageId, Reason, ReasonCode, Remedy, Revision};
use process::Output;

use crate::{
    error_with_diagnostic, is_cmdline_tools_java_error, is_cmdline_tools_progress_prefix,
    java_not_ready_error, unrecognized, NormalizedOutput,
};

pub fn parse_list(output: &Output) -> Result<Vec<Package>, Error> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        None,
        Installed,
        Available,
        Updates,
    }

    let normalized = NormalizedOutput::from(output);
    reject_known_error(output, &normalized)?;
    if normalized.status != Some(0) {
        return Err(unrecognized(output, "sdkmanager list command failed"));
    }

    let mut section = Section::None;
    let mut saw_available_section = false;
    let mut available = Vec::new();

    for line in &normalized.stdout {
        if is_progress_line(line) {
            continue;
        }
        if line.eq_ignore_ascii_case("installed packages:") {
            section = Section::Installed;
            continue;
        }
        if line.eq_ignore_ascii_case("available packages:") {
            section = Section::Available;
            saw_available_section = true;
            continue;
        }
        if line.eq_ignore_ascii_case("available updates:") {
            section = Section::Updates;
            continue;
        }
        if is_table_header_or_divider(line)
            || line.starts_with("(no installed packages")
            || line.starts_with("(no available packages")
        {
            continue;
        }
        match section {
            Section::None => {
                return Err(unrecognized(
                    output,
                    "sdkmanager list output has unexpected header",
                ));
            }
            Section::Installed => {
                let _ = parse_list_row(output, line, true)?;
            }
            Section::Available => {
                available.push(parse_list_row(output, line, false)?);
            }
            Section::Updates => {}
        }
    }

    if !saw_available_section {
        return Err(unrecognized(
            output,
            "sdkmanager list output is missing available packages section",
        ));
    }

    Ok(available)
}

pub fn parse_progress_ratio(line: &str) -> Option<f64> {
    let (ratio, _) = parse_progress_frame(line)?;
    Some(ratio)
}

/// Parses a `sdkmanager` progress bar into an operation progress update.
///
/// Repository metadata preparation phases (`Loading local repository`, `Fetch remote`,
/// `Computing updates`) each run their own `0%..100%` bar before package download begins,
/// so they are reported as indeterminate (`Some(None)`) to prevent `Event::Progress` from
/// jumping to `1.0` and resetting back to `0.0`.
pub fn parse_transfer_progress_ratio(line: &str) -> Option<Option<f64>> {
    let (ratio, stage) = parse_progress_frame(line)?;
    if stage.starts_with("Loading local repository")
        || stage.starts_with("Loading package information")
        || stage.starts_with("Fetch remote")
        || stage.starts_with("Computing updates")
    {
        Some(None)
    } else {
        Some(Some(ratio))
    }
}

fn parse_progress_frame(line: &str) -> Option<(f64, &str)> {
    let trimmed = line.trim_start();
    if !trimmed.starts_with('[') {
        return None;
    }
    let (_, after_bracket) = trimmed.split_once(']')?;
    let after_bracket = after_bracket.trim_start();
    let (percent_token, rest) = after_bracket
        .split_once(char::is_whitespace)
        .unwrap_or((after_bracket, ""));
    let number = percent_token.strip_suffix('%')?;
    let percent: u32 = number.parse().ok()?;
    if percent > 100 {
        return None;
    }
    Some((f64::from(percent) / 100.0, rest.trim()))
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

fn parse_list_row(output: &Output, line: &str, installed: bool) -> Result<Package, Error> {
    let (path_token, version_token) = if line.contains('|') {
        let mut columns = line.split('|').map(str::trim);
        let Some(path) = columns.next().filter(|value| !value.is_empty()) else {
            return Err(unrecognized(
                output,
                "sdkmanager list row is missing package path",
            ));
        };
        let Some(version) = columns.next().filter(|value| !value.is_empty()) else {
            return Err(unrecognized(
                output,
                "sdkmanager list row is missing package version",
            ));
        };
        (path, version)
    } else {
        let mut tokens = line.split_whitespace();
        let Some(path) = tokens.next() else {
            return Err(unrecognized(output, "sdkmanager list row is empty"));
        };
        let Some(version) = tokens.next() else {
            return Err(unrecognized(
                output,
                "sdkmanager list row is missing package version",
            ));
        };
        (path, version)
    };

    let id = PackageId::parse(path_token)
        .map_err(|_| unrecognized(output, "sdkmanager package identifier is invalid"))?;
    let revision = if version_token.eq_ignore_ascii_case("unknown") {
        Field::Unavailable
    } else {
        let rev = Revision::from_str(version_token)
            .map_err(|_| unrecognized(output, "sdkmanager package revision is invalid"))?;
        Field::present(rev)
    };
    Ok(Package {
        id,
        revision,
        installed,
    })
}

fn is_progress_line(line: &str) -> bool {
    is_cmdline_tools_progress_prefix(line)
        || line.eq_ignore_ascii_case("done")
        || parse_progress_ratio(line).is_some()
}

fn is_table_header_or_divider(line: &str) -> bool {
    let columns = line.split('|').map(str::trim).collect::<Vec<_>>();
    if columns.is_empty() {
        return false;
    }
    let first = columns[0];
    first.eq_ignore_ascii_case("path")
        || first.eq_ignore_ascii_case("id")
        || columns
            .iter()
            .all(|column| !column.is_empty() && column.chars().all(|ch| ch == '-'))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum KnownSdkManagerError {
    PackageNotFound,
    LicenseNotAccepted,
    RemoteIndexUnavailable,
    DowngradeRequiresForce,
    ChecksumFailed,
}

impl KnownSdkManagerError {
    fn code_and_message(self) -> (ErrorCode, &'static str) {
        match self {
            Self::PackageNotFound => (ErrorCode::PackageNotFound, "Android SDK package not found"),
            Self::LicenseNotAccepted => (
                ErrorCode::PreconditionFailed,
                "Android SDK license has not been accepted",
            ),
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
        let lower = line.to_ascii_lowercase();
        if is_cmdline_tools_java_error(&lower) {
            return Err(java_not_ready_error(output, "sdkmanager"));
        }
        let known = if line.contains("Failed to find package ")
            || line.contains("Unable to find package ")
            || (line.starts_with("Package ") && line.ends_with(" not found."))
            || line == "None of the specified packages were found."
        {
            Some(KnownSdkManagerError::PackageNotFound)
        } else if lower.contains("skipping following packages as the license is not accepted")
            || lower.contains("licenses or those of the packages they depend on were not accepted")
        {
            Some(KnownSdkManagerError::LicenseNotAccepted)
        } else if line.contains("No remote reference found")
            || line.contains("Failed to fetch URL")
            || line.contains("Failed to download any source lists")
        {
            Some(KnownSdkManagerError::RemoteIndexUnavailable)
        } else if line.contains("The requested update includes a downgrade") {
            Some(KnownSdkManagerError::DowngradeRequiresForce)
        } else if line.starts_with("Checksum verification failed") {
            Some(KnownSdkManagerError::ChecksumFailed)
        } else {
            None
        };
        if let Some(kind) = known {
            let (code, message) = kind.code_and_message();
            let mut error = error_with_diagnostic(output, code, message);
            if kind == KnownSdkManagerError::LicenseNotAccepted {
                error.reasons = vec![Reason::with_remedies(
                    ReasonCode::ToolNotReady,
                    message,
                    vec![Remedy::manual(
                        "accept Android SDK licenses or configure policy.license_acceptance = allow",
                        None,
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
    fn replays_recorded_package_list_with_progress_and_updates_sections() {
        let output = Fixture::load(include_str!(
            "../../../fixtures/linux-arm64/sdkmanager/20.0/list.json"
        ))
        .output();
        let packages = parse_list(&output).unwrap();
        assert_eq!(packages.len(), 8);
        assert!(packages.iter().all(|package| !package.installed));
        let image = packages
            .iter()
            .find(|pkg| pkg.id.render_slash() == "system-images/android-36/google_apis/arm64-v8a")
            .unwrap();
        assert_eq!(image.revision.as_value().unwrap().components, [7]);
    }

    #[test]
    fn classifies_missing_packages_and_unaccepted_licenses_even_when_exit_status_is_zero() {
        let install_missing = Fixture::load(include_str!(
            "../../../fixtures/linux-arm64/sdkmanager/20.0/missing-package.json"
        ))
        .output();
        assert_eq!(
            require_success(&install_missing, "install")
                .unwrap_err()
                .code,
            ErrorCode::PackageNotFound
        );

        let uninstall_missing = Fixture::load(include_str!(
            "../../../fixtures/linux-arm64/sdkmanager/20.0/uninstall-missing-package.json"
        ))
        .output();
        assert_eq!(
            require_success(&uninstall_missing, "uninstall")
                .unwrap_err()
                .code,
            ErrorCode::PackageNotFound
        );

        let unaccepted_license = Fixture::load(include_str!(
            "../../../fixtures/linux-arm64/sdkmanager/20.0/unaccepted-license.json"
        ))
        .output();
        let license_err = require_success(&unaccepted_license, "install").unwrap_err();
        assert_eq!(license_err.code, ErrorCode::PreconditionFailed);
        assert_eq!(license_err.reasons.len(), 1);
        assert_eq!(license_err.reasons[0].code, ReasonCode::ToolNotReady);
    }

    #[test]
    fn parses_progress_ratios_and_distinguishes_transfer_from_metadata_phases() {
        assert_eq!(
            parse_progress_ratio("[=========                              ] 25% Fetch remote..."),
            Some(0.25)
        );
        assert_eq!(
            parse_transfer_progress_ratio(
                "[=======================================] 100% Computing updates..."
            ),
            Some(None)
        );
        assert_eq!(
            parse_transfer_progress_ratio(
                "[====================                   ] 50% Downloading..."
            ),
            Some(Some(0.5))
        );
        assert_eq!(
            parse_transfer_progress_ratio(
                "[=======================================] 100% Unzipping..."
            ),
            Some(Some(1.0))
        );
        assert_eq!(parse_progress_ratio("Installed packages:"), None);
    }
}
