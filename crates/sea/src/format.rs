//! Versioned payload envelope appended to a PNE executable.
//!
//! The payload stores a JSON manifest followed by the concatenated file
//! contents. A fixed-size trailer at the end of the executable identifies the
//! payload, its format version, the manifest and data lengths, and a BLAKE3
//! checksum. Readers validate every length and path before exposing file data.

use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Marker immediately before the fixed payload trailer.
pub const MAGIC: &[u8; 16] = b"PNE_SEA_PAYLOAD\n";
/// Payload format version understood by this crate.
pub const VERSION: u32 = 1;
/// Size of the fixed trailer at the end of a self-extracting executable.
pub const TRAILER_LEN: usize = 16 + 4 + 8 + 8 + 32;
/// Maximum number of files a payload may contain.
pub const MAX_FILES: usize = 100_000;
/// Maximum size of the JSON manifest in bytes.
pub const MAX_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;
/// Maximum size of all file contents in a payload.
pub const MAX_DATA_BYTES: u64 = 512 * 1024 * 1024;
/// Maximum length of one payload path in bytes.
pub const MAX_PATH_BYTES: usize = 4096;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct Manifest {
    version: u32,
    entry: String,
    files: Vec<ManifestFile>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct ManifestFile {
    path: String,
    offset: u64,
    len: u64,
    executable: bool,
}

/// One file to include in a payload.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PayloadFile {
    /// Relative payload path using `/` separators.
    pub path: String,
    /// File contents.
    pub contents: Vec<u8>,
    /// Whether extraction should preserve an executable permission bit.
    pub executable: bool,
}

/// A validated, parsed self-extracting payload.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Payload {
    manifest: Manifest,
    data: Vec<u8>,
}

/// One file view exposed by [`Payload::entries`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Entry<'a> {
    /// Relative payload path using `/` separators.
    pub path: &'a str,
    /// File contents.
    pub contents: &'a [u8],
    /// Whether extraction should preserve an executable permission bit.
    pub executable: bool,
}

impl Payload {
    /// Validates file paths and assembles a payload from in-memory contents.
    ///
    /// # Errors
    ///
    /// Returns [`PayloadError::UnsafePath`] for unsafe or non-UTF-8 paths,
    /// [`PayloadError::DuplicatePath`] for repeated paths, and
    /// [`PayloadError::MissingEntry`] when the entry is not among the files.
    pub fn new(entry: String, files: Vec<PayloadFile>) -> Result<Self, PayloadError> {
        validate_path(&entry)?;
        if files.len() > MAX_FILES {
            return Err(PayloadError::TooManyFiles);
        }
        let mut seen = HashSet::with_capacity(files.len());
        let mut manifest_files = Vec::with_capacity(files.len());
        let mut data = Vec::new();
        for file in files {
            validate_path(&file.path)?;
            if !seen.insert(file.path.clone()) {
                return Err(PayloadError::DuplicatePath(file.path));
            }
            let len = u64::try_from(file.contents.len()).map_err(|_| PayloadError::TooLarge)?;
            let total = u64::try_from(data.len())
                .ok()
                .and_then(|offset| offset.checked_add(len))
                .ok_or(PayloadError::TooLarge)?;
            if total > MAX_DATA_BYTES {
                return Err(PayloadError::TooLarge);
            }
            let offset = u64::try_from(data.len()).map_err(|_| PayloadError::TooLarge)?;
            data.extend_from_slice(&file.contents);
            manifest_files.push(ManifestFile {
                path: file.path,
                offset,
                len,
                executable: file.executable,
            });
        }
        if !seen.contains(&entry) {
            return Err(PayloadError::MissingEntry(entry));
        }
        Ok(Self {
            manifest: Manifest {
                version: VERSION,
                entry,
                files: manifest_files,
            },
            data,
        })
    }

    /// Returns the relative path of the executable application entry.
    pub fn entry_path(&self) -> &str {
        &self.manifest.entry
    }

    /// Returns the number of files in the payload.
    pub fn file_count(&self) -> usize {
        self.manifest.files.len()
    }

    /// Returns the total size of the file contents in bytes.
    pub fn data_len(&self) -> usize {
        self.data.len()
    }

    /// Iterates over the validated payload files.
    pub fn entries(&self) -> impl Iterator<Item = Entry<'_>> {
        self.manifest.files.iter().map(|file| {
            let start = file.offset as usize;
            let end = start + file.len as usize;
            Entry {
                path: &file.path,
                contents: &self.data[start..end],
                executable: file.executable,
            }
        })
    }

    /// Serializes the manifest, contents, and trailer into one byte sequence.
    ///
    /// # Errors
    ///
    /// Returns [`PayloadError::InvalidManifest`] if the manifest cannot be
    /// serialized and [`PayloadError::TooLarge`] when lengths overflow.
    pub fn encode(&self) -> Result<Vec<u8>, PayloadError> {
        let manifest = serde_json::to_vec(&self.manifest).map_err(PayloadError::InvalidManifest)?;
        let manifest_len = u64::try_from(manifest.len()).map_err(|_| PayloadError::TooLarge)?;
        let data_len = u64::try_from(self.data.len()).map_err(|_| PayloadError::TooLarge)?;
        let capacity = manifest
            .len()
            .checked_add(self.data.len())
            .and_then(|len| len.checked_add(TRAILER_LEN))
            .ok_or(PayloadError::TooLarge)?;
        let mut encoded = Vec::with_capacity(capacity);
        encoded.extend_from_slice(&manifest);
        encoded.extend_from_slice(&self.data);
        let checksum = blake3::hash(&encoded);
        encoded.extend_from_slice(MAGIC);
        encoded.extend_from_slice(&VERSION.to_le_bytes());
        encoded.extend_from_slice(&manifest_len.to_le_bytes());
        encoded.extend_from_slice(&data_len.to_le_bytes());
        encoded.extend_from_slice(checksum.as_bytes());
        Ok(encoded)
    }

    /// Reads a payload from the end of a file.
    ///
    /// Returns `Ok(None)` when the file does not end with a payload trailer.
    ///
    /// # Errors
    ///
    /// Returns [`PayloadError`] when a trailer is present but truncated,
    /// corrupt, unsupported, or structurally invalid.
    pub fn read_from_path(path: impl AsRef<Path>) -> Result<Option<Self>, PayloadError> {
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        Self::read_from_file(&mut file, len)
    }

    /// Reads a payload appended to the running executable.
    ///
    /// Returns `Ok(None)` when the executable has no payload.
    ///
    /// # Errors
    ///
    /// Returns [`PayloadError`] when a payload trailer is present but invalid.
    pub fn from_current_executable() -> Result<Option<Self>, PayloadError> {
        Self::read_from_path(std::env::current_exe()?)
    }

    fn read_from_file(file: &mut File, file_len: u64) -> Result<Option<Self>, PayloadError> {
        if file_len < TRAILER_LEN as u64 {
            return Ok(None);
        }
        file.seek(SeekFrom::End(-(TRAILER_LEN as i64)))?;
        let mut trailer = [0_u8; TRAILER_LEN];
        file.read_exact(&mut trailer)?;
        if &trailer[..MAGIC.len()] != MAGIC {
            return Ok(None);
        }
        let version_start = MAGIC.len();
        let version = u32::from_le_bytes(
            trailer[version_start..version_start + 4]
                .try_into()
                .map_err(|_| PayloadError::Truncated)?,
        );
        if version != VERSION {
            return Err(PayloadError::UnsupportedVersion(version));
        }
        let manifest_start = version_start + 4;
        let data_start = manifest_start + 8;
        let manifest_len = u64::from_le_bytes(
            trailer[manifest_start..manifest_start + 8]
                .try_into()
                .map_err(|_| PayloadError::Truncated)?,
        );
        let data_len = u64::from_le_bytes(
            trailer[data_start..data_start + 8]
                .try_into()
                .map_err(|_| PayloadError::Truncated)?,
        );
        let checksum_start = data_start + 8;
        if manifest_len > MAX_MANIFEST_BYTES || data_len > MAX_DATA_BYTES {
            return Err(PayloadError::TooLarge);
        }
        let payload_len = manifest_len
            .checked_add(data_len)
            .ok_or(PayloadError::Truncated)?;
        let total_len = payload_len
            .checked_add(TRAILER_LEN as u64)
            .ok_or(PayloadError::Truncated)?;
        if total_len > file_len {
            return Err(PayloadError::Truncated);
        }
        let payload_start = file_len - total_len;
        let manifest_len = usize::try_from(manifest_len).map_err(|_| PayloadError::TooLarge)?;
        let payload_len = usize::try_from(payload_len).map_err(|_| PayloadError::TooLarge)?;
        let mut payload = vec![0_u8; payload_len];
        file.seek(SeekFrom::Start(payload_start))?;
        file.read_exact(&mut payload)?;
        let expected_checksum = &trailer[checksum_start..checksum_start + 32];
        if blake3::hash(&payload).as_bytes() != expected_checksum {
            return Err(PayloadError::ChecksumMismatch);
        }
        let (manifest_bytes, data) = payload.split_at(manifest_len);
        let manifest: Manifest =
            serde_json::from_slice(manifest_bytes).map_err(PayloadError::InvalidManifest)?;
        Self::validate_manifest(manifest, data.to_vec()).map(Some)
    }

    fn validate_manifest(manifest: Manifest, data: Vec<u8>) -> Result<Self, PayloadError> {
        if manifest.version != VERSION {
            return Err(PayloadError::UnsupportedVersion(manifest.version));
        }
        validate_path(&manifest.entry)?;
        if manifest.files.len() > MAX_FILES {
            return Err(PayloadError::TooManyFiles);
        }
        let mut seen = HashSet::with_capacity(manifest.files.len());
        let mut expected_offset = 0_u64;
        for file in &manifest.files {
            validate_path(&file.path)?;
            if !seen.insert(file.path.as_str()) {
                return Err(PayloadError::DuplicatePath(file.path.clone()));
            }
            if file.offset != expected_offset {
                return Err(PayloadError::Truncated);
            }
            expected_offset = file
                .offset
                .checked_add(file.len)
                .ok_or(PayloadError::Truncated)?;
            if expected_offset > data.len() as u64 {
                return Err(PayloadError::Truncated);
            }
        }
        if expected_offset != data.len() as u64 {
            return Err(PayloadError::Truncated);
        }
        if !seen.contains(manifest.entry.as_str()) {
            return Err(PayloadError::MissingEntry(manifest.entry));
        }
        Ok(Self { manifest, data })
    }
}

/// Validates a relative payload path.
///
/// Payload paths use `/` separators, must be relative, and may not contain
/// empty, `.`, `..`, or colon-bearing components. Backslashes are rejected so
/// that a payload validated on one platform cannot escape extraction on
/// another.
///
/// # Errors
///
/// Returns [`PayloadError::UnsafePath`] when the path is invalid.
pub fn validate_path(path: &str) -> Result<(), PayloadError> {
    if path.is_empty() || path.len() > MAX_PATH_BYTES || path.contains('\0') || path.contains('\\')
    {
        return Err(PayloadError::UnsafePath(path.to_owned()));
    }
    for component in path.split('/') {
        if component.is_empty() || component == "." || component == ".." || component.contains(':')
        {
            return Err(PayloadError::UnsafePath(path.to_owned()));
        }
    }
    Ok(())
}

/// Failure while building, reading, or validating a self-extracting payload.
#[derive(Debug, thiserror::Error)]
pub enum PayloadError {
    /// The filesystem or executable stream could not be read.
    #[error("could not access self-contained payload: {0}")]
    Io(#[source] std::io::Error),
    /// The manifest is not valid JSON or does not match the expected schema.
    #[error("payload manifest is invalid: {0}")]
    InvalidManifest(#[source] serde_json::Error),
    /// The payload uses a format version this executable does not understand.
    #[error("unsupported self-contained payload version {0}")]
    UnsupportedVersion(u32),
    /// The declared lengths do not fit the executable or the manifest.
    #[error("self-contained payload is truncated or has invalid lengths")]
    Truncated,
    /// The checksum does not match the stored manifest and contents.
    #[error("self-contained payload checksum does not match")]
    ChecksumMismatch,
    /// A path could escape the extraction directory.
    #[error("self-contained payload contains an unsafe path: {0}")]
    UnsafePath(String),
    /// The manifest names the same path more than once.
    #[error("self-contained payload contains a duplicate path: {0}")]
    DuplicatePath(String),
    /// The declared entry is not part of the payload.
    #[error("self-contained payload is missing its entry: {0}")]
    MissingEntry(String),
    /// A payload exceeds the supported size or count limits.
    #[error("self-contained payload exceeds supported limits")]
    TooLarge,
    /// The manifest contains more files than the supported limit.
    #[error("self-contained payload contains too many files")]
    TooManyFiles,
}

impl From<std::io::Error> for PayloadError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}
