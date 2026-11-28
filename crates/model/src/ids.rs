use std::{cmp::Ordering, fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize};

use crate::error::ModelError;

/// Validated identifier of an Android virtual device.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct AvdId(String);

impl AvdId {
    /// Validates and constructs an AVD identifier.
    pub fn new(value: impl Into<String>) -> Result<Self, ModelError> {
        let value = value.into();
        if value.is_empty() {
            return Err(ModelError::EmptyIdentifier);
        }
        if value == "." || value == ".." || value.contains('/') || value.contains('\\') {
            return Err(ModelError::InvalidIdentifier(value));
        }
        Ok(Self(value))
    }

    /// Returns the identifier text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AvdId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Validated adb device serial.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct Serial(String);

impl Serial {
    /// Validates and constructs a serial.
    pub fn new(value: impl Into<String>) -> Result<Self, ModelError> {
        let value = value.into();
        if value.is_empty() {
            return Err(ModelError::EmptyIdentifier);
        }
        Ok(Self(value))
    }

    /// Returns the serial text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Serial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Validated identifier of a device hardware profile.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct ProfileId(String);

impl ProfileId {
    /// Validates and constructs a profile identifier.
    pub fn new(value: impl Into<String>) -> Result<Self, ModelError> {
        let value = value.into();
        if value.is_empty() {
            return Err(ModelError::EmptyIdentifier);
        }
        Ok(Self(value))
    }

    /// Returns the profile identifier text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ProfileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Validated identifier of an emulator snapshot.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct SnapshotId(String);

impl SnapshotId {
    /// Validates and constructs a snapshot identifier.
    pub fn new(value: impl Into<String>) -> Result<Self, ModelError> {
        let value = value.into();
        if value.is_empty() {
            return Err(ModelError::EmptyIdentifier);
        }
        if value.starts_with('.')
            || value.starts_with('-')
            || value.contains('/')
            || value.contains('\\')
            || value
                .chars()
                .any(|ch| ch.is_whitespace() || ch.is_control() || matches!(ch, '"' | '\'' | ';'))
        {
            return Err(ModelError::InvalidIdentifier(value));
        }
        Ok(Self(value))
    }

    /// Returns the snapshot identifier text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SnapshotId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

macro_rules! deserialize_validated_identifier {
    ($identifier:ty) => {
        impl<'de> Deserialize<'de> for $identifier {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: Deserializer<'de>,
            {
                let value = String::deserialize(deserializer)?;
                Self::new(value).map_err(serde::de::Error::custom)
            }
        }
    };
}

deserialize_validated_identifier!(AvdId);
deserialize_validated_identifier!(Serial);
deserialize_validated_identifier!(ProfileId);
deserialize_validated_identifier!(SnapshotId);

/// Structured identifier of an Android SDK package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PackageId {
    /// Package category and root directory.
    pub kind: PackageKind,
    /// API or platform component.
    pub api: Option<String>,
    /// Image tag or package channel.
    pub tag: Option<String>,
    /// Guest ABI for a system image.
    pub abi: Option<String>,
    /// Remaining package-specific path suffix.
    pub qualifier: Option<String>,
}

impl<'de> Deserialize<'de> for PackageId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Raw {
            kind: PackageKind,
            api: Option<String>,
            tag: Option<String>,
            abi: Option<String>,
            qualifier: Option<String>,
        }

        let raw = Raw::deserialize(deserializer)?;
        let id = Self {
            kind: raw.kind,
            api: raw.api,
            tag: raw.tag,
            abi: raw.abi,
            qualifier: raw.qualifier,
        };
        id.validate().map_err(serde::de::Error::custom)?;
        Ok(id)
    }
}

impl PackageId {
    /// Renders the identifier as normalized path components.
    pub fn segments(&self) -> Vec<String> {
        let mut segments = vec![self.kind.directory().to_owned()];
        if let Some(api) = &self.api {
            if api.starts_with("android-") || self.kind != PackageKind::SystemImage {
                segments.push(api.clone());
            } else {
                segments.push(format!("android-{api}"));
            }
        }
        if let Some(tag) = &self.tag {
            segments.push(tag.clone());
        }
        if let Some(abi) = &self.abi {
            segments.push(abi.clone());
        }
        if let Some(qualifier) = &self.qualifier {
            segments.push(qualifier.clone());
        }
        segments
    }

    /// Renders the identifier in repository semicolon notation.
    pub fn render_semicolon(&self) -> String {
        self.segments().join(";")
    }

    /// Renders the identifier as an SDK-relative slash path.
    pub fn render_slash(&self) -> String {
        self.segments().join("/")
    }

    /// Validates that the package identifier contains only safe, non-empty path segments
    /// and satisfies category-specific field requirements.
    pub fn validate(&self) -> Result<(), ModelError> {
        let raw_string = self.render_slash();
        let segments = self.segments();
        if segments.is_empty() {
            return Err(ModelError::EmptyIdentifier);
        }
        for segment in &segments {
            if segment.is_empty()
                || segment == "."
                || segment == ".."
                || segment.contains('\\')
                || segment.contains('*')
                || segment
                    .split('/')
                    .any(|part| part.is_empty() || part == "." || part == "..")
            {
                return Err(ModelError::InvalidIdentifier(raw_string));
            }
        }
        match self.kind {
            PackageKind::SystemImage => {
                if self.api.as_deref().map_or(true, str::is_empty)
                    || self.tag.as_deref().map_or(true, str::is_empty)
                    || self.abi.as_deref().map_or(true, str::is_empty)
                {
                    return Err(ModelError::InvalidIdentifier(raw_string));
                }
            }
            PackageKind::Platform | PackageKind::BuildTools => {
                if self.api.as_deref().map_or(true, str::is_empty) {
                    return Err(ModelError::InvalidIdentifier(raw_string));
                }
            }
            PackageKind::Other => {
                if self.qualifier.as_deref().map_or(true, str::is_empty) {
                    return Err(ModelError::InvalidIdentifier(raw_string));
                }
            }
            PackageKind::Emulator
            | PackageKind::PlatformTools
            | PackageKind::CommandLineTools => {}
        }
        Ok(())
    }

    /// Parses a semicolon- or slash-separated SDK package path.
    pub fn parse(value: &str) -> Result<Self, ModelError> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(ModelError::EmptyIdentifier);
        }
        if trimmed.contains('\\') || trimmed.contains('*') {
            return Err(ModelError::InvalidIdentifier(value.into()));
        }
        let segments = trimmed
            .split([';', '/'])
            .filter(|segment| !segment.is_empty())
            .collect::<Vec<_>>();
        if segments.is_empty()
            || segments
                .iter()
                .any(|segment| *segment == "." || *segment == "..")
        {
            return Err(ModelError::InvalidIdentifier(value.into()));
        }
        let id = match segments[0] {
            "system-images" if segments.len() >= 4 => Self {
                kind: PackageKind::SystemImage,
                api: Some(
                    segments[1]
                        .strip_prefix("android-")
                        .unwrap_or(segments[1])
                        .into(),
                ),
                tag: Some(segments[2].into()),
                abi: Some(segments[3].into()),
                qualifier: (segments.len() > 4).then(|| segments[4..].join("/")),
            },
            "system-images" => return Err(ModelError::InvalidIdentifier(value.into())),
            "platforms" if segments.len() >= 2 => Self {
                kind: PackageKind::Platform,
                api: Some(segments[1].into()),
                tag: None,
                abi: None,
                qualifier: (segments.len() > 2).then(|| segments[2..].join("/")),
            },
            "platforms" => return Err(ModelError::InvalidIdentifier(value.into())),
            "build-tools" if segments.len() >= 2 => Self {
                kind: PackageKind::BuildTools,
                api: Some(segments[1].into()),
                tag: None,
                abi: None,
                qualifier: (segments.len() > 2).then(|| segments[2..].join("/")),
            },
            "build-tools" => return Err(ModelError::InvalidIdentifier(value.into())),
            "emulator" => Self {
                kind: PackageKind::Emulator,
                api: None,
                tag: None,
                abi: None,
                qualifier: (segments.len() > 1).then(|| segments[1..].join("/")),
            },
            "platform-tools" => Self {
                kind: PackageKind::PlatformTools,
                api: None,
                tag: None,
                abi: None,
                qualifier: (segments.len() > 1).then(|| segments[1..].join("/")),
            },
            "cmdline-tools" => Self {
                kind: PackageKind::CommandLineTools,
                api: None,
                tag: None,
                abi: None,
                qualifier: (segments.len() > 1).then(|| segments[1..].join("/")),
            },
            _ => Self {
                kind: PackageKind::Other,
                api: None,
                tag: None,
                abi: None,
                qualifier: Some(segments.join("/")),
            },
        };
        id.validate()?;
        Ok(id)
    }
}

impl FromStr for PackageId {
    type Err = ModelError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

/// Category of an Android SDK package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PackageKind {
    /// Emulator guest system image.
    SystemImage,
    /// Android API platform.
    Platform,
    /// Android build tools.
    BuildTools,
    /// Emulator package.
    Emulator,
    /// adb and related platform tools.
    PlatformTools,
    /// Modern SDK command-line tools.
    CommandLineTools,
    /// Package without a dedicated category.
    Other,
}

impl PackageKind {
    /// Returns the package's SDK root directory name.
    pub fn directory(self) -> &'static str {
        match self {
            Self::SystemImage => "system-images",
            Self::Platform => "platforms",
            Self::BuildTools => "build-tools",
            Self::Emulator => "emulator",
            Self::PlatformTools => "platform-tools",
            Self::CommandLineTools => "cmdline-tools",
            Self::Other => "other",
        }
    }
}

/// Comparable dotted revision with an optional suffix.
#[derive(Debug, Clone, Serialize)]
pub struct Revision {
    /// Numeric dotted components with insignificant trailing zeroes removed.
    pub components: Vec<u64>,
    /// Optional non-empty text following the first hyphen.
    pub suffix: Option<String>,
}

impl Revision {
    fn normalized(mut components: Vec<u64>, suffix: Option<String>) -> Option<Self> {
        while components.last() == Some(&0) && components.len() > 1 {
            components.pop();
        }
        if components.is_empty() {
            return None;
        }
        Some(Self {
            components,
            suffix: suffix.filter(|value| !value.is_empty()),
        })
    }
}

impl FromStr for Revision {
    type Err = ModelError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (numbers, suffix) = value
            .split_once('-')
            .map_or((value, None), |(a, b)| (a, Some(b)));
        let components = numbers
            .split('.')
            .map(|component| {
                component
                    .parse()
                    .map_err(|_| ModelError::InvalidRevision(value.into()))
            })
            .collect::<Result<Vec<u64>, _>>()?;
        Self::normalized(components, suffix.map(str::to_owned))
            .ok_or_else(|| ModelError::InvalidRevision(value.into()))
    }
}

impl<'de> Deserialize<'de> for Revision {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Raw {
            components: Vec<u64>,
            suffix: Option<String>,
        }

        let raw = Raw::deserialize(deserializer)?;
        Self::normalized(raw.components, raw.suffix)
            .ok_or_else(|| serde::de::Error::custom("revision must have a numeric component"))
    }
}

impl PartialEq for Revision {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Revision {}

impl Ord for Revision {
    fn cmp(&self, other: &Self) -> Ordering {
        let length = self.components.len().max(other.components.len());
        for index in 0..length {
            let left = self.components.get(index).copied().unwrap_or_default();
            let right = other.components.get(index).copied().unwrap_or_default();
            match left.cmp(&right) {
                Ordering::Equal => continue,
                ordering => return ordering,
            }
        }
        self.suffix.cmp(&other.suffix)
    }
}

impl PartialOrd for Revision {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Revision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, component) in self.components.iter().enumerate() {
            if index > 0 {
                f.write_str(".")?;
            }
            write!(f, "{component}")?;
        }
        if let Some(suffix) = &self.suffix {
            write!(f, "-{suffix}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revisions_compare_without_trailing_zero_significance() {
        let left: Revision = "7".parse().unwrap();
        let right: Revision = "7.0.0".parse().unwrap();
        assert_eq!(left, right);
        assert_eq!(left.cmp(&right), Ordering::Equal);
    }

    #[test]
    fn package_id_renders_system_image_paths() {
        let id = PackageId {
            kind: PackageKind::SystemImage,
            api: Some("36.1".into()),
            tag: Some("google_apis".into()),
            abi: Some("arm64-v8a".into()),
            qualifier: None,
        };
        assert_eq!(
            id.render_semicolon(),
            "system-images;android-36.1;google_apis;arm64-v8a"
        );
        assert_eq!(
            id.render_slash(),
            "system-images/android-36.1/google_apis/arm64-v8a"
        );
    }

    #[test]
    fn identifier_deserialization_preserves_constructor_invariants() {
        assert!(serde_json::from_str::<AvdId>(r#""../phone""#).is_err());
        assert!(serde_json::from_str::<Serial>(r#""""#).is_err());
        assert!(serde_json::from_str::<ProfileId>(r#""""#).is_err());
        assert!(serde_json::from_str::<SnapshotId>(r#""""#).is_err());
        assert!(serde_json::from_str::<SnapshotId>(r#""../snap""#).is_err());
        assert!(serde_json::from_str::<SnapshotId>(r#"".hidden""#).is_err());
        assert!(serde_json::from_str::<SnapshotId>(r#""-wipe-data""#).is_err());
        assert!(serde_json::from_str::<SnapshotId>(r#""bad;name""#).is_err());
        assert!(serde_json::from_str::<SnapshotId>(r#""bad name""#).is_err());

        let id = serde_json::from_str::<AvdId>(r#""phone""#).unwrap();
        assert_eq!(id.as_str(), "phone");
        let snap = serde_json::from_str::<SnapshotId>(r#""default_boot""#).unwrap();
        assert_eq!(snap.as_str(), "default_boot");
    }

    #[test]
    fn revision_deserialization_normalizes_like_parsing() {
        let revision =
            serde_json::from_str::<Revision>(r#"{"components":[37,1,0],"suffix":""}"#).unwrap();
        assert_eq!(revision.components, [37, 1]);
        assert_eq!(revision.suffix, None);
        assert!(serde_json::from_str::<Revision>(r#"{"components":[],"suffix":null}"#).is_err());
    }

    #[test]
    fn package_id_parses_and_validates_paths() {
        let sys_img =
            PackageId::parse("system-images/android-36/google_apis_playstore/arm64-v8a").unwrap();
        assert_eq!(sys_img.kind, PackageKind::SystemImage);
        assert_eq!(sys_img.api.as_deref(), Some("36"));
        assert_eq!(sys_img.tag.as_deref(), Some("google_apis_playstore"));
        assert_eq!(sys_img.abi.as_deref(), Some("arm64-v8a"));

        let platform = PackageId::parse("platforms;android-35").unwrap();
        assert_eq!(platform.kind, PackageKind::Platform);
        assert_eq!(platform.api.as_deref(), Some("android-35"));

        assert!(PackageId::parse("").is_err());
        assert!(PackageId::parse("system-images/android-36").is_err());
        assert!(PackageId::parse("system-images/../android-36/google_apis/arm64-v8a").is_err());
        assert!(PackageId::parse("system-images/*").is_err());
        assert!(serde_json::from_str::<PackageId>(
            r#"{"kind":"system_image","api":null,"tag":"google_apis","abi":"arm64-v8a","qualifier":null}"#
        )
        .is_err());
    }
}
