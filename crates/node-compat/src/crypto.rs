//! Node-compatible digest and integrity verification interfaces.

use base64::Engine;
use cas::integrity::IntegrityHash;
use sha2::Digest;
use std::collections::TryReserveError;

/// Hash algorithms provided by the native compatibility surface.
///
/// # Examples
///
/// Select [`Self::Sha256`] when producing a Node-style SHA-256 digest.
///
/// # Errors
///
/// This enum has no error condition.
///
/// # Panics
///
/// This enum cannot panic.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DigestAlgorithm {
    /// SHA-256 digest.
    Sha256,
    /// SHA-384 digest.
    Sha384,
    /// SHA-512 digest.
    Sha512,
    /// BLAKE3 digest.
    Blake3,
}

/// Text encodings supported for digest output.
///
/// # Examples
///
/// Select [`Self::Hex`] for the common `digest('hex')` representation.
///
/// # Errors
///
/// This enum has no error condition.
///
/// # Panics
///
/// This enum cannot panic.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DigestEncoding {
    /// Lowercase hexadecimal output.
    Hex,
    /// Standard padded Base64 output.
    Base64,
    /// URL-safe Base64 output without padding.
    Base64Url,
}

/// Hash algorithms supported by HMAC operations.
///
/// # Examples
///
/// Select [`Self::Sha256`] for a Node `createHmac('sha256', key)` equivalent.
///
/// # Errors
///
/// This enum has no error condition.
///
/// # Panics
///
/// This enum cannot panic.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HmacAlgorithm {
    /// HMAC with SHA-256.
    Sha256,
    /// HMAC with SHA-384.
    Sha384,
    /// HMAC with SHA-512.
    Sha512,
}

/// Stateful hash value that accepts input in chunks and finalizes once.
///
/// # Examples
///
/// Create a SHA-256 context, update it with several byte chunks, then call [`Self::digest`].
///
/// # Errors
///
/// Updating or finalizing after the first successful finalization returns
/// [`HashContextError::AlreadyFinalized`].
///
/// # Panics
///
/// This type's operations do not panic.
pub struct HashContext {
    state: Option<HashState>,
}

enum HashState {
    Sha256(sha2::Sha256),
    Sha384(sha2::Sha384),
    Sha512(sha2::Sha512),
    Blake3(Box<blake3::Hasher>),
}

impl HashContext {
    /// Creates a streaming hash context for the selected algorithm.
    ///
    /// # Examples
    ///
    /// Use [`DigestAlgorithm::Sha512`] for integrity-compatible hashing.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn new(algorithm: DigestAlgorithm) -> Self {
        let state = match algorithm {
            DigestAlgorithm::Sha256 => HashState::Sha256(sha2::Sha256::new()),
            DigestAlgorithm::Sha384 => HashState::Sha384(sha2::Sha384::new()),
            DigestAlgorithm::Sha512 => HashState::Sha512(sha2::Sha512::new()),
            DigestAlgorithm::Blake3 => HashState::Blake3(Box::new(blake3::Hasher::new())),
        };
        Self { state: Some(state) }
    }

    /// Appends bytes to the streaming digest.
    ///
    /// # Examples
    ///
    /// Call repeatedly with successive chunks from a reader.
    ///
    /// # Errors
    ///
    /// Returns [`HashContextError::AlreadyFinalized`] after [`Self::digest`] succeeds.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn update(&mut self, content: &[u8]) -> Result<(), HashContextError> {
        let state = self
            .state
            .as_mut()
            .ok_or(HashContextError::AlreadyFinalized)?;
        match state {
            HashState::Sha256(hasher) => hasher.update(content),
            HashState::Sha384(hasher) => hasher.update(content),
            HashState::Sha512(hasher) => hasher.update(content),
            HashState::Blake3(hasher) => {
                hasher.update(content);
            }
        }
        Ok(())
    }

    /// Finalizes the digest and encodes it in the requested format.
    ///
    /// The context becomes unusable after this call succeeds.
    ///
    /// # Examples
    ///
    /// Call with [`DigestEncoding::Hex`] to produce a lowercase hexadecimal digest.
    ///
    /// # Errors
    ///
    /// Returns [`HashContextError::AlreadyFinalized`] after an earlier successful call.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn digest(&mut self, encoding: DigestEncoding) -> Result<String, HashContextError> {
        let state = self
            .state
            .take()
            .ok_or(HashContextError::AlreadyFinalized)?;
        let bytes = match state {
            HashState::Sha256(hasher) => hasher.finalize().to_vec(),
            HashState::Sha384(hasher) => hasher.finalize().to_vec(),
            HashState::Sha512(hasher) => hasher.finalize().to_vec(),
            HashState::Blake3(hasher) => hasher.finalize().as_bytes().to_vec(),
        };
        Ok(encode_digest(&bytes, encoding))
    }
}

/// Failure caused by reusing a finalized streaming hash.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum HashContextError {
    /// The digest context has already been finalized.
    #[error("hash context has already been finalized")]
    AlreadyFinalized,
}

/// Computes a digest and encodes it as text.
///
/// # Examples
///
/// ```
/// use node_compat::crypto::{digest, DigestAlgorithm, DigestEncoding};
/// assert_eq!(
///     digest(b"abc", DigestAlgorithm::Sha256, DigestEncoding::Hex),
///     "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
/// );
/// ```
///
/// # Errors
///
/// This function has no error condition because algorithm and encoding are enums.
///
/// # Panics
///
/// This function does not panic.
pub fn digest(content: &[u8], algorithm: DigestAlgorithm, encoding: DigestEncoding) -> String {
    match algorithm {
        DigestAlgorithm::Sha256 => encode_digest(&sha2::Sha256::digest(content), encoding),
        DigestAlgorithm::Sha384 => encode_digest(&sha2::Sha384::digest(content), encoding),
        DigestAlgorithm::Sha512 => encode_digest(&sha2::Sha512::digest(content), encoding),
        DigestAlgorithm::Blake3 => encode_digest(blake3::hash(content).as_bytes(), encoding),
    }
}

/// Computes a keyed HMAC and encodes the result.
///
/// # Examples
///
/// ```
/// use node_compat::crypto::{DigestEncoding, HmacAlgorithm, hmac_digest};
/// let signature = hmac_digest(b"secret", b"message", HmacAlgorithm::Sha256, DigestEncoding::Hex)?;
/// assert_eq!(signature.len(), 64);
/// # Ok::<(), node_compat::crypto::HmacError>(())
/// ```
///
/// # Errors
///
/// Returns [`HmacError::InvalidKey`] if the selected HMAC implementation rejects the key.
///
/// # Panics
///
/// This function never panics.
pub fn hmac_digest(
    key: &[u8],
    content: &[u8],
    algorithm: HmacAlgorithm,
    encoding: DigestEncoding,
) -> Result<String, HmacError> {
    let bytes = match algorithm {
        HmacAlgorithm::Sha256 => compute_hmac::<hmac::Hmac<sha2::Sha256>>(key, content)?,
        HmacAlgorithm::Sha384 => compute_hmac::<hmac::Hmac<sha2::Sha384>>(key, content)?,
        HmacAlgorithm::Sha512 => compute_hmac::<hmac::Hmac<sha2::Sha512>>(key, content)?,
    };
    Ok(encode_digest(&bytes, encoding))
}

/// Verifies an HMAC signature with the selected hash algorithm.
///
/// Signature comparison uses the HMAC implementation's constant-time verification path.
///
/// # Examples
///
/// ```
/// use node_compat::crypto::{HmacAlgorithm, hmac_verify};
/// let valid = hmac_verify(b"secret", b"message", &[], HmacAlgorithm::Sha256)?;
/// assert!(!valid);
/// # Ok::<(), node_compat::crypto::HmacError>(())
/// ```
///
/// # Errors
///
/// Returns [`HmacError::InvalidKey`] if HMAC initialization rejects the key.
/// A signature mismatch returns `Ok(false)`.
///
/// # Panics
///
/// This function never panics.
pub fn hmac_verify(
    key: &[u8],
    content: &[u8],
    signature: &[u8],
    algorithm: HmacAlgorithm,
) -> Result<bool, HmacError> {
    match algorithm {
        HmacAlgorithm::Sha256 => verify_hmac::<hmac::Hmac<sha2::Sha256>>(key, content, signature),
        HmacAlgorithm::Sha384 => verify_hmac::<hmac::Hmac<sha2::Sha384>>(key, content, signature),
        HmacAlgorithm::Sha512 => verify_hmac::<hmac::Hmac<sha2::Sha512>>(key, content, signature),
    }
}

/// Compares equal-length byte slices without data-dependent early exits.
///
/// # Examples
///
/// ```
/// use node_compat::crypto::timing_safe_equal;
/// assert!(timing_safe_equal(b"signature", b"signature")?);
/// # Ok::<(), node_compat::crypto::TimingSafeEqualError>(())
/// ```
///
/// # Errors
///
/// Returns [`TimingSafeEqualError::LengthMismatch`] when the inputs have different lengths.
///
/// # Panics
///
/// This function never panics.
pub fn timing_safe_equal(left: &[u8], right: &[u8]) -> Result<bool, TimingSafeEqualError> {
    if left.len() != right.len() {
        return Err(TimingSafeEqualError::LengthMismatch {
            left: left.len(),
            right: right.len(),
        });
    }
    Ok(bool::from(subtle::ConstantTimeEq::ct_eq(left, right)))
}

/// Fills a byte vector with cryptographically secure operating-system randomness.
///
/// # Examples
///
/// ```
/// use node_compat::crypto::random_bytes;
/// let nonce = random_bytes(32)?;
/// assert_eq!(nonce.len(), 32);
/// # Ok::<(), node_compat::crypto::RandomBytesError>(())
/// ```
///
/// # Errors
///
/// Returns [`RandomBytesError::Allocation`] when memory cannot be reserved and
/// [`RandomBytesError::Entropy`] when the operating system cannot provide random bytes.
///
/// # Panics
///
/// This function does not panic.
pub fn random_bytes(length: usize) -> Result<Vec<u8>, RandomBytesError> {
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(RandomBytesError::Allocation)?;
    bytes.resize(length, 0);
    getrandom::getrandom(&mut bytes).map_err(RandomBytesError::Entropy)?;
    Ok(bytes)
}

fn compute_hmac<M: hmac::Mac + hmac::digest::KeyInit>(
    key: &[u8],
    content: &[u8],
) -> Result<Vec<u8>, HmacError> {
    let mut mac = <M as hmac::Mac>::new_from_slice(key).map_err(|_| HmacError::InvalidKey)?;
    mac.update(content);
    Ok(mac.finalize().into_bytes().to_vec())
}

fn verify_hmac<M: hmac::Mac + hmac::digest::KeyInit>(
    key: &[u8],
    content: &[u8],
    signature: &[u8],
) -> Result<bool, HmacError> {
    let mut mac = <M as hmac::Mac>::new_from_slice(key).map_err(|_| HmacError::InvalidKey)?;
    mac.update(content);
    Ok(mac.verify_slice(signature).is_ok())
}

/// Failure to initialize a keyed HMAC.
///
/// # Examples
///
/// This error is returned by [`hmac_digest`] when a key is rejected.
///
/// # Errors
///
/// This enum describes errors returned by HMAC operations.
///
/// # Panics
///
/// This enum cannot panic.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum HmacError {
    /// The selected HMAC implementation rejected the supplied key.
    #[error("HMAC implementation rejected the key")]
    InvalidKey,
}

/// Failure to perform a constant-time byte comparison.
///
/// # Examples
///
/// Match [`Self::LengthMismatch`] before treating two values as signatures.
///
/// # Errors
///
/// This type is returned by [`timing_safe_equal`].
///
/// # Panics
///
/// This enum cannot panic.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum TimingSafeEqualError {
    /// Constant-time comparison requires equal-length inputs.
    #[error("timing-safe comparison requires equal lengths, found {left} and {right}")]
    LengthMismatch {
        /// Length of the first input.
        left: usize,
        /// Length of the second input.
        right: usize,
    },
}

/// Failure to allocate or fill a cryptographically random byte buffer.
///
/// # Examples
///
/// Match [`Self::Entropy`] when the operating-system random source is unavailable.
///
/// # Errors
///
/// This type is returned by [`random_bytes`].
///
/// # Panics
///
/// This enum cannot panic.
#[derive(Debug, thiserror::Error)]
pub enum RandomBytesError {
    /// The requested output buffer could not be allocated.
    #[error("could not allocate random byte buffer: {0}")]
    Allocation(#[source] TryReserveError),
    /// The operating system could not supply random bytes.
    #[error("operating system random source failed: {0}")]
    Entropy(getrandom::Error),
}

fn encode_digest(bytes: &[u8], encoding: DigestEncoding) -> String {
    match encoding {
        DigestEncoding::Hex => hex::encode(bytes),
        DigestEncoding::Base64 => base64::engine::general_purpose::STANDARD.encode(bytes),
        DigestEncoding::Base64Url => base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes),
    }
}

/// Verifies content against a typed integrity digest.
///
/// # Examples
///
/// ```
/// use cas::integrity::IntegrityHash;
/// use node_compat::crypto::verify_integrity;
/// let integrity = IntegrityHash::sha512(b"package");
/// assert!(verify_integrity(b"package", &integrity));
/// ```
///
/// # Errors
///
/// This function has no error condition; a digest mismatch returns false.
///
/// # Panics
///
/// This function never panics.
pub fn verify_integrity(content: &[u8], expected: &IntegrityHash) -> bool {
    expected.verify(content)
}
