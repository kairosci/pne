//! Strong integrity digest primitives for package archives and stored content.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::de::{Error as DeError, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha512};
use std::fmt::{Display, Formatter};
use std::str::FromStr;
use thiserror::Error;

/// Supported content integrity algorithms.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum IntegrityAlgorithm {
    /// SHA-512 using standard Subresource Integrity base64 encoding.
    Sha512,
    /// BLAKE3 using lowercase hexadecimal encoding.
    Blake3,
}

/// An algorithm-tagged digest that can be parsed from an integrity string.
///
/// # Examples
///
/// ```
/// use cas::integrity::IntegrityHash;
/// let digest = IntegrityHash::sha512(b"package");
/// assert!(digest.verify(b"package"));
/// ```
///
/// # Errors
///
/// Parsing an encoded value returns [`IntegrityHashError`] for unknown algorithms,
/// invalid encodings, or digests with invalid lengths.
///
/// # Panics
///
/// Hashing and verification never panic.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IntegrityHash {
    algorithm: IntegrityAlgorithm,
    digest: Vec<u8>,
}

impl IntegrityHash {
    /// Computes a SHA-512 Subresource Integrity digest.
    ///
    /// # Examples
    ///
    /// ```
    /// use cas::integrity::IntegrityHash;
    /// assert!(IntegrityHash::sha512(b"x").to_string().starts_with("sha512-"));
    /// ```
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn sha512(bytes: &[u8]) -> Self {
        Self {
            algorithm: IntegrityAlgorithm::Sha512,
            digest: Sha512::digest(bytes).to_vec(),
        }
    }

    /// Computes a BLAKE3 integrity digest.
    ///
    /// # Examples
    ///
    /// ```
    /// use cas::integrity::IntegrityHash;
    /// assert!(IntegrityHash::blake3(b"x").to_string().starts_with("blake3-"));
    /// ```
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn blake3(bytes: &[u8]) -> Self {
        Self {
            algorithm: IntegrityAlgorithm::Blake3,
            digest: blake3::hash(bytes).as_bytes().to_vec(),
        }
    }

    /// Returns the hash algorithm represented by the digest.
    ///
    /// # Examples
    ///
    /// ```
    /// use cas::integrity::{IntegrityAlgorithm, IntegrityHash};
    /// assert_eq!(IntegrityHash::sha512(b"x").algorithm(), IntegrityAlgorithm::Sha512);
    /// ```
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub const fn algorithm(&self) -> IntegrityAlgorithm {
        self.algorithm
    }

    /// Verifies content using the digest algorithm.
    ///
    /// # Examples
    ///
    /// ```
    /// use cas::integrity::IntegrityHash;
    /// assert!(IntegrityHash::sha512(b"x").verify(b"x"));
    /// ```
    ///
    /// # Errors
    ///
    /// This method has no error condition; a mismatch returns `false`.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn verify(&self, bytes: &[u8]) -> bool {
        let actual = match self.algorithm {
            IntegrityAlgorithm::Sha512 => Sha512::digest(bytes).to_vec(),
            IntegrityAlgorithm::Blake3 => blake3::hash(bytes).as_bytes().to_vec(),
        };
        actual.len() == self.digest.len()
            && actual
                .iter()
                .zip(&self.digest)
                .fold(0u8, |difference, (left, right)| difference | (left ^ right))
                == 0
    }

    /// Compares a precomputed digest with this integrity value.
    ///
    /// # Examples
    ///
    /// Compute the selected algorithm's digest while streaming bytes, then compare it.
    ///
    /// # Errors
    ///
    /// This method has no error condition; a mismatch returns `false`.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn verify_digest(&self, digest: &[u8]) -> bool {
        digest.len() == self.digest.len()
            && digest
                .iter()
                .zip(&self.digest)
                .fold(0u8, |difference, (left, right)| difference | (left ^ right))
                == 0
    }
}

impl Display for IntegrityHash {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self.algorithm {
            IntegrityAlgorithm::Sha512 => {
                write!(formatter, "sha512-{}", STANDARD.encode(&self.digest))
            }
            IntegrityAlgorithm::Blake3 => write!(formatter, "blake3-{}", hex::encode(&self.digest)),
        }
    }
}

impl FromStr for IntegrityHash {
    type Err = IntegrityHashError;

    fn from_str(source: &str) -> Result<Self, Self::Err> {
        let (algorithm, encoded) = source
            .split_once('-')
            .ok_or(IntegrityHashError::MissingSeparator)?;
        let (algorithm, digest) = match algorithm {
            "sha512" => {
                let digest = STANDARD
                    .decode(encoded)
                    .map_err(IntegrityHashError::InvalidEncoding)?;
                if digest.len() != 64 {
                    return Err(IntegrityHashError::InvalidLength {
                        algorithm: IntegrityAlgorithm::Sha512,
                        actual: digest.len(),
                    });
                }
                (IntegrityAlgorithm::Sha512, digest)
            }
            "blake3" => {
                let digest = hex::decode(encoded).map_err(IntegrityHashError::InvalidHex)?;
                if digest.len() != 32 {
                    return Err(IntegrityHashError::InvalidLength {
                        algorithm: IntegrityAlgorithm::Blake3,
                        actual: digest.len(),
                    });
                }
                (IntegrityAlgorithm::Blake3, digest)
            }
            other => return Err(IntegrityHashError::UnsupportedAlgorithm(other.to_owned())),
        };
        Ok(Self { algorithm, digest })
    }
}

impl Serialize for IntegrityHash {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for IntegrityHash {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct IntegrityVisitor;

        impl Visitor<'_> for IntegrityVisitor {
            type Value = IntegrityHash;

            fn expecting(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a supported algorithm-tagged integrity digest")
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: DeError,
            {
                IntegrityHash::from_str(value).map_err(E::custom)
            }
        }

        deserializer.deserialize_str(IntegrityVisitor)
    }
}

/// Failure to parse an algorithm-tagged integrity digest.
#[derive(Debug, Error)]
pub enum IntegrityHashError {
    /// The input does not contain an algorithm separator.
    #[error("integrity digest must contain an algorithm separator")]
    MissingSeparator,
    /// The input names an unsupported digest algorithm.
    #[error("unsupported integrity algorithm: {0}")]
    UnsupportedAlgorithm(String),
    /// The digest encoding contains invalid base64 data.
    #[error("invalid base64 integrity encoding: {0}")]
    InvalidEncoding(#[source] base64::DecodeError),
    /// The digest encoding contains invalid hexadecimal data.
    #[error("invalid hexadecimal integrity encoding: {0}")]
    InvalidHex(#[source] hex::FromHexError),
    /// The decoded digest has an unexpected length.
    #[error("{algorithm:?} digest has invalid length {actual}")]
    InvalidLength {
        /// Algorithm whose digest length is invalid.
        algorithm: IntegrityAlgorithm,
        /// Number of decoded digest bytes.
        actual: usize,
    },
}
