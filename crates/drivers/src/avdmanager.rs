use model::{Error, ErrorCode, Field, FormFactor, Profile, ProfileId};
use process::Output;

use crate::{
    error_with_diagnostic, is_cmdline_tools_java_error, is_cmdline_tools_progress_prefix,
    java_not_ready_error, unrecognized, NormalizedOutput,
};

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
    let Some(header_index) = lines
        .iter()
        .position(|line| line.eq_ignore_ascii_case("available devices definitions:"))
    else {
        return Err(unrecognized(
            output,
            "avdmanager device list header is missing",
        ));
    };

    parse_verbose_devices(output, &lines[header_index + 1..])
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
    let mut current_oem: Option<String> = None;
    let mut current_tag: Option<String> = None;

    let flush = |profiles: &mut Vec<Profile>,
                 current_id: &mut Option<ProfileId>,
                 current_name: &mut Option<String>,
                 current_oem: &mut Option<String>,
                 current_tag: &mut Option<String>| {
        if let Some(id) = current_id.take() {
            let name_str = current_name.take().filter(|name| !name.is_empty());
            let oem_str = current_oem.take().filter(|oem| !oem.is_empty());
            let tag_str = current_tag.take().filter(|tag| !tag.is_empty());
            let form_factor = FormFactor::classify_catalog_entry(
                id.as_str(),
                name_str.as_deref(),
                tag_str.as_deref(),
            )
            .map_or(Field::Unavailable, Field::present);
            let display_name = name_str.map_or(Field::Unavailable, Field::present);
            let oem = oem_str.map_or(Field::Unavailable, Field::present);
            let tag = tag_str.map_or(Field::Inapplicable, Field::present);
            profiles.push(Profile {
                id,
                display_name,
                oem,
                tag,
                form_factor,
            });
        }
    };

    for line in lines {
        if line.chars().all(|ch| ch == '-') {
            flush(
                &mut profiles,
                &mut current_id,
                &mut current_name,
                &mut current_oem,
                &mut current_tag,
            );
            continue;
        }
        if let Some(rest) = line.strip_prefix("id:") {
            flush(
                &mut profiles,
                &mut current_id,
                &mut current_name,
                &mut current_oem,
                &mut current_tag,
            );
            let id_str = parse_quoted_id(rest).ok_or_else(|| {
                unrecognized(output, "avdmanager device entry is missing quoted id")
            })?;
            let id = ProfileId::new(id_str)
                .map_err(|_| unrecognized(output, "avdmanager device identifier is invalid"))?;
            current_id = Some(id);
            continue;
        }
        if let Some(name) = strip_field(line, "Name") {
            if current_id.is_none() {
                return Err(unrecognized(
                    output,
                    "avdmanager device Name appeared before id",
                ));
            }
            current_name = Some(name.to_owned());
            continue;
        }
        if let Some(oem) = strip_field(line, "OEM") {
            if current_id.is_none() {
                return Err(unrecognized(
                    output,
                    "avdmanager device OEM appeared before id",
                ));
            }
            current_oem = Some(oem.to_owned());
            continue;
        }
        if let Some(tag) = strip_field(line, "Tag") {
            if current_id.is_none() {
                return Err(unrecognized(
                    output,
                    "avdmanager device Tag appeared before id",
                ));
            }
            current_tag = Some(tag.to_owned());
        }
    }
    flush(
        &mut profiles,
        &mut current_id,
        &mut current_name,
        &mut current_oem,
        &mut current_tag,
    );

    if profiles.is_empty() {
        return Err(unrecognized(
            output,
            "avdmanager device list contained no device definitions",
        ));
    }
    Ok(profiles)
}

fn strip_field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(key)?.trim_start();
    rest.strip_prefix(':').map(str::trim)
}

fn parse_quoted_id(rest: &str) -> Option<&str> {
    let start = rest.find('"')? + 1;
    let end = rest.rfind('"')?;
    (end >= start).then(|| &rest[start..end])
}

fn is_progress_line(line: &str) -> bool {
    is_cmdline_tools_progress_prefix(line)
        || crate::sdkmanager::parse_progress_ratio(line).is_some()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum KnownAvdManagerError {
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
        if is_cmdline_tools_java_error(&lower) {
            return Err(java_not_ready_error(output, "avdmanager"));
        }
        let known = if line.contains("already exists") {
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
            return Err(error_with_diagnostic(output, code, message));
        }
    }
    Ok(())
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

        let check = |id: &str,
                     expected_name: &str,
                     expected_oem: &str,
                     expected_tag: Field<String>,
                     expected_ff: FormFactor| {
            let profile = profiles.iter().find(|p| p.id.as_str() == id).unwrap();
            assert_eq!(
                profile.display_name.as_value().map(String::as_str),
                Some(expected_name)
            );
            assert_eq!(
                profile.oem.as_value().map(String::as_str),
                Some(expected_oem)
            );
            assert_eq!(profile.tag, expected_tag);
            assert_eq!(profile.form_factor, Field::present(expected_ff));
        };

        check(
            "ai_glasses_displayless",
            "Audio Glasses",
            "Google",
            Field::present("ai-glasses".into()),
            FormFactor::Xr,
        );
        check(
            "automotive_1024p_landscape",
            "Automotive (1024p landscape)",
            "Google",
            Field::present("android-automotive-playstore".into()),
            FormFactor::Automotive,
        );
        check(
            "Galaxy Nexus",
            "Galaxy Nexus",
            "Google",
            Field::Inapplicable,
            FormFactor::Phone,
        );
        check(
            "desktop_large",
            "Large Desktop",
            "Google",
            Field::present("android-desktop".into()),
            FormFactor::Desktop,
        );
        check(
            "medium_phone",
            "Medium Phone",
            "Generic",
            Field::Inapplicable,
            FormFactor::Phone,
        );
        check(
            "medium_tablet",
            "Medium Tablet",
            "Generic",
            Field::Inapplicable,
            FormFactor::Tablet,
        );
        check(
            "pixel_9",
            "Pixel 9",
            "Google",
            Field::Inapplicable,
            FormFactor::Phone,
        );
        check(
            "wearos_large_round",
            "Wear OS Large Round",
            "Google",
            Field::present("android-wear".into()),
            FormFactor::Wear,
        );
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
