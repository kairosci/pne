//! Validated package names and semantic version requirements.

use semver::{Version, VersionReq};
use serde::de::{Error as DeError, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt::{Display, Formatter};
use std::str::FromStr;
use thiserror::Error;

/// A validated npm package name, optionally scoped as @scope/name.
///
/// # Examples
///
/// ```
/// use lockfile::package::PackageName;
/// let name = PackageName::parse("@pnpm/core")?;
/// assert_eq!(name.as_str(), "@pnpm/core");
/// # Ok::<(), lockfile::package::PackageNameError>(())
/// ```
///
/// # Errors
///
/// Parsing returns PackageNameError when the name is empty, too long, malformed,
/// or contains characters disallowed by npm package naming rules.
///
/// # Panics
///
/// Parsing and access never panic.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct PackageName(String);

impl PackageName {
    /// Validates and constructs a package name.
    ///
    /// # Examples
    ///
    /// ```
    /// use lockfile::package::PackageName;
    /// assert!(PackageName::parse("left-pad").is_ok());
    /// ```
    ///
    /// # Errors
    ///
    /// Returns PackageNameError when the input violates npm naming rules.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn parse(source: &str) -> Result<Self, PackageNameError> {
        if source.is_empty() {
            return Err(PackageNameError::Empty);
        }
        if source.len() > 214 {
            return Err(PackageNameError::TooLong(source.len()));
        }
        let valid = if let Some(scoped) = source.strip_prefix('@') {
            let Some((scope, name)) = scoped.split_once('/') else {
                return Err(PackageNameError::InvalidScope);
            };
            !scope.is_empty()
                && !name.is_empty()
                && !name.contains('/')
                && valid_segment(scope)
                && valid_segment(name)
        } else {
            !source.contains('/') && !source.starts_with(['.', '_']) && valid_segment(source)
        };
        if !valid {
            return Err(PackageNameError::InvalidName(source.to_owned()));
        }
        Ok(Self(source.to_owned()))
    }

    /// Returns the validated package name as a string slice.
    ///
    /// # Examples
    ///
    /// ```
    /// use lockfile::package::PackageName;
    /// assert_eq!(PackageName::parse("react")?.as_str(), "react");
    /// # Ok::<(), lockfile::package::PackageNameError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn valid_segment(segment: &str) -> bool {
    segment.bytes().all(|byte| {
        byte.is_ascii_lowercase()
            || byte.is_ascii_digit()
            || matches!(byte, b'-' | b'_' | b'.' | b'~')
    }) && !segment.is_empty()
}

impl Display for PackageName {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl FromStr for PackageName {
    type Err = PackageNameError;

    fn from_str(source: &str) -> Result<Self, Self::Err> {
        Self::parse(source)
    }
}

impl Serialize for PackageName {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for PackageName {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct NameVisitor;

        impl Visitor<'_> for NameVisitor {
            type Value = PackageName;

            fn expecting(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a valid npm package name")
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: DeError,
            {
                PackageName::parse(value).map_err(E::custom)
            }
        }

        deserializer.deserialize_str(NameVisitor)
    }
}

/// Failure to parse a package name.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum PackageNameError {
    /// The package name is empty.
    #[error("package name is empty")]
    Empty,
    /// The package name is longer than 214 bytes.
    #[error("package name length {0} exceeds 214 bytes")]
    TooLong(usize),
    /// A scoped name is missing a scope or package segment.
    #[error("scoped package name must have the form @scope/name")]
    InvalidScope,
    /// The package name contains an invalid segment or character.
    #[error("invalid package name: {0}")]
    InvalidName(String),
}

/// A validated semantic version requirement.
///
/// # Examples
///
/// ```
/// use lockfile::package::SemverRequirement;
/// let requirement = SemverRequirement::parse("^1.2.3")?;
/// assert!(requirement.matches(&semver::Version::new(1, 9, 0)));
/// # Ok::<(), lockfile::package::SemverRequirementError>(())
/// ```
///
/// # Errors
///
/// Parsing returns SemverRequirementError when the input is not a valid
/// semantic version requirement.
///
/// # Panics
///
/// Parsing, matching, and serialization never panic.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SemverRequirement {
    source: String,
    parsed: VersionReq,
}

impl SemverRequirement {
    /// Parses and stores a semantic version requirement.
    ///
    /// # Examples
    ///
    /// ```
    /// use lockfile::package::SemverRequirement;
    /// assert!(SemverRequirement::parse("~2.4").is_ok());
    /// ```
    ///
    /// # Errors
    ///
    /// Returns SemverRequirementError when the requirement syntax is invalid.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn parse(source: &str) -> Result<Self, SemverRequirementError> {
        let parsed = VersionReq::parse(source).map_err(SemverRequirementError::Invalid)?;
        let canonical = parsed.to_string();
        Ok(Self {
            source: canonical,
            parsed,
        })
    }

    /// Returns the canonical textual requirement.
    ///
    /// # Examples
    ///
    /// ```
    /// use lockfile::package::SemverRequirement;
    /// assert_eq!(SemverRequirement::parse("^1.2.3")?.as_str(), "^1.2.3");
    /// # Ok::<(), lockfile::package::SemverRequirementError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn as_str(&self) -> &str {
        &self.source
    }

    /// Tests whether a version satisfies this requirement.
    ///
    /// # Examples
    ///
    /// ```
    /// use lockfile::package::SemverRequirement;
    /// let range = SemverRequirement::parse("^1.2.3")?;
    /// assert!(range.matches(&semver::Version::new(1, 3, 0)));
    /// # Ok::<(), lockfile::package::SemverRequirementError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// This method has no error condition; a non-matching version returns false.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn matches(&self, version: &Version) -> bool {
        self.parsed.matches(version)
    }
}

impl Display for SemverRequirement {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.source)
    }
}

impl FromStr for SemverRequirement {
    type Err = SemverRequirementError;

    fn from_str(source: &str) -> Result<Self, Self::Err> {
        Self::parse(source)
    }
}

impl Serialize for SemverRequirement {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.source)
    }
}

impl<'de> Deserialize<'de> for SemverRequirement {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct RequirementVisitor;

        impl Visitor<'_> for RequirementVisitor {
            type Value = SemverRequirement;

            fn expecting(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a semantic version requirement")
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: DeError,
            {
                SemverRequirement::parse(value).map_err(E::custom)
            }
        }

        deserializer.deserialize_str(RequirementVisitor)
    }
}

/// Failure to parse a semantic version requirement.
#[derive(Debug, Error)]
pub enum SemverRequirementError {
    /// The semantic version requirement syntax is invalid.
    #[error("invalid semantic version requirement: {0}")]
    Invalid(#[source] semver::Error),
}
