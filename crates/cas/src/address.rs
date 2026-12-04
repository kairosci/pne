//! Strong content-address primitives for the package store.

use serde::de::{Error as DeError, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt::{Display, Formatter};
use std::str::FromStr;
use thiserror::Error;

/// A BLAKE3 content identifier encoded as 32 digest bytes.
///
/// # Examples
///
/// ```
/// use cas::address::ContentAddress;
/// let address = ContentAddress::hash(b"archive");
/// assert_eq!(address.as_bytes().len(), 32);
/// ```
///
/// # Errors
///
/// Construction from encoded text returns [`ContentAddressError`] for malformed hex
/// or a digest with a length other than 32 bytes.
///
/// # Panics
///
/// Content hashing and byte access never panic.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ContentAddress([u8; 32]);

impl ContentAddress {
    /// Computes a BLAKE3 content address from bytes.
    ///
    /// # Examples
    ///
    /// ```
    /// use cas::address::ContentAddress;
    /// let first = ContentAddress::hash(b"value");
    /// let second = ContentAddress::hash(b"value");
    /// assert_eq!(first, second);
    /// ```
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn hash(bytes: &[u8]) -> Self {
        Self(*blake3::hash(bytes).as_bytes())
    }

    /// Constructs an address from an already-computed 32-byte digest.
    ///
    /// # Examples
    ///
    /// ```
    /// use cas::address::ContentAddress;
    /// let address = ContentAddress::from_digest([7; 32]);
    /// assert_eq!(address.as_bytes(), &[7; 32]);
    /// ```
    ///
    /// # Errors
    ///
    /// This method has no error condition because the array length is enforced by its type.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub const fn from_digest(digest: [u8; 32]) -> Self {
        Self(digest)
    }

    /// Returns the digest bytes without allocating.
    ///
    /// # Examples
    ///
    /// ```
    /// use cas::address::ContentAddress;
    /// assert_eq!(ContentAddress::hash(b"x").as_bytes().len(), 32);
    /// ```
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Returns the canonical lowercase hexadecimal representation.
    ///
    /// # Examples
    ///
    /// ```
    /// use cas::address::ContentAddress;
    /// assert_eq!(ContentAddress::from_digest([0; 32]).to_hex().len(), 64);
    /// ```
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }
}

impl Display for ContentAddress {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.to_hex())
    }
}

impl FromStr for ContentAddress {
    type Err = ContentAddressError;

    fn from_str(source: &str) -> Result<Self, Self::Err> {
        if source.len() != 64 {
            return Err(ContentAddressError::InvalidLength(source.len()));
        }
        let mut digest = [0; 32];
        hex::decode_to_slice(source, &mut digest).map_err(ContentAddressError::InvalidHex)?;
        Ok(Self(digest))
    }
}

impl Serialize for ContentAddress {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for ContentAddress {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct AddressVisitor;

        impl Visitor<'_> for AddressVisitor {
            type Value = ContentAddress;

            fn expecting(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a 64-character hexadecimal BLAKE3 digest")
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: DeError,
            {
                ContentAddress::from_str(value).map_err(E::custom)
            }
        }

        deserializer.deserialize_str(AddressVisitor)
    }
}

/// Failure to parse a hexadecimal content address.
#[derive(Debug, Error)]
pub enum ContentAddressError {
    /// The input contains a non-hexadecimal character.
    #[error("content address is not valid hexadecimal: {0}")]
    InvalidHex(#[source] hex::FromHexError),
    /// The input does not encode exactly 32 digest bytes.
    #[error("content address must contain 64 hexadecimal characters, found {0}")]
    InvalidLength(usize),
}
