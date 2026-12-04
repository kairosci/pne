#![warn(missing_docs)]

//! Streaming archive decoding and safe extraction interfaces for PNE.
//!
//! # Examples
//!
//! ```
//! use tarball::TarballFormat;
//!
//! assert_eq!(TarballFormat::from_extension("pkg.tgz"), Some(TarballFormat::Gzip));
//! ```

use std::io::{self, Read};
use std::path::{Component, Path};

use cas::address::ContentAddress;
use cas::integrity::{IntegrityAlgorithm, IntegrityHash};
use cas::transaction::StoreTransaction;
use flate2::read::MultiGzDecoder;
use sha2::{Digest, Sha512};
use thiserror::Error;

/// Supported package archive compression formats.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TarballFormat {
    /// Gzip-compressed tar archive.
    Gzip,
    /// Zstandard-compressed tar archive.
    Zstandard,
}

impl TarballFormat {
    /// Infers an archive format from a package filename.
    ///
    /// # Examples
    ///
    /// ```
    /// use tarball::TarballFormat;
    /// assert_eq!(TarballFormat::from_extension("pkg.tar.zst"), Some(TarballFormat::Zstandard));
    /// ```
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn from_extension(name: &str) -> Option<Self> {
        if name.ends_with(".tgz") || name.ends_with(".tar.gz") {
            Some(Self::Gzip)
        } else if name.ends_with(".tar.zst") {
            Some(Self::Zstandard)
        } else {
            None
        }
    }
}

/// A validated regular file extracted from an archive into the content store.
///
/// # Examples
///
/// Ingest results identify each member by its archive-relative path and CAS address.
///
/// # Errors
///
/// This value has no error condition.
///
/// # Panics
///
/// Accessing this value never panics.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExtractedFile {
    /// Path within the package archive.
    pub path: String,
    /// Content address of the staged file bytes.
    pub address: ContentAddress,
    /// Permission bits recorded in the archive header.
    pub mode: u32,
}

/// Validates an archive path against traversal and absolute-path attacks.
///
/// # Examples
///
/// `validate_archive_path("package/index.js")` accepts a normal member path.
///
/// # Errors
///
/// Returns [`TarballError::UnsafePath`] for absolute paths, parent traversal, or empty names.
///
/// # Panics
///
/// This function never panics.
pub fn validate_archive_path(source: &str) -> Result<(), TarballError> {
    if source.is_empty()
        || source.contains('\0')
        || source.starts_with('/')
        || source.starts_with('\\')
    {
        return Err(TarballError::UnsafePath(source.to_owned()));
    }
    if source.as_bytes().get(1) == Some(&b':') {
        return Err(TarballError::UnsafePath(source.to_owned()));
    }
    let portable = source.replace('\\', "/");
    if portable.split('/').any(|component| component == "..") {
        return Err(TarballError::UnsafePath(source.to_owned()));
    }
    if Path::new(source).components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return Err(TarballError::UnsafePath(source.to_owned()));
    }
    Ok(())
}

/// Streaming gzip or Zstandard tar ingestion into a CAS transaction.
///
/// # Examples
///
/// Construct a processor with an expected integrity digest and pass a compressed reader.
///
/// # Errors
///
/// Ingestion returns errors for malformed archives, unsafe paths, unsupported entries,
/// I/O failures, or integrity mismatches.
///
/// # Panics
///
/// Ingestion does not panic.
pub struct TarballStreamProcessor {
    format: TarballFormat,
    expected_integrity: Option<IntegrityHash>,
}

impl TarballStreamProcessor {
    /// Creates an archive processor with an optional compressed-stream integrity digest.
    ///
    /// # Examples
    ///
    /// `TarballStreamProcessor::new(TarballFormat::Gzip, None)` disables digest checking.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn new(format: TarballFormat, expected_integrity: Option<IntegrityHash>) -> Self {
        Self {
            format,
            expected_integrity,
        }
    }

    /// Decodes archive members, stages regular file contents, and verifies compressed bytes.
    ///
    /// The caller commits the transaction only after this method succeeds, so integrity or
    /// archive failures leave all staged files unpublished.
    ///
    /// # Examples
    ///
    /// Pass a compressed reader and a mutable CAS transaction.
    ///
    /// # Errors
    ///
    /// Returns [`TarballError`] when decoding, extraction, staging, or integrity verification fails.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn ingest<R: Read>(
        &self,
        source: R,
        transaction: &mut StoreTransaction,
    ) -> Result<Vec<ExtractedFile>, TarballError> {
        let result = self.ingest_inner(source, transaction);
        if result.is_err() {
            transaction.abort();
        }
        result
    }

    fn ingest_inner<R: Read>(
        &self,
        source: R,
        transaction: &mut StoreTransaction,
    ) -> Result<Vec<ExtractedFile>, TarballError> {
        let digest_reader = DigestReader::new(source);
        let (files, digest) = match self.format {
            TarballFormat::Gzip => {
                let decoder = MultiGzDecoder::new(digest_reader);
                let (files, mut decoder) = extract_members(decoder, transaction)?;
                io::copy(&mut decoder, &mut io::sink()).map_err(TarballError::Io)?;
                let digest_reader = decoder.into_inner();
                (files, digest_reader.finish())
            }
            TarballFormat::Zstandard => {
                let decoder =
                    zstd::stream::read::Decoder::new(digest_reader).map_err(TarballError::Io)?;
                let (files, mut decoder) = extract_members(decoder, transaction)?;
                io::copy(&mut decoder, &mut io::sink()).map_err(TarballError::Io)?;
                let buffered = decoder.finish();
                let digest_reader = buffered.into_inner();
                (files, digest_reader.finish())
            }
        };
        if let Some(expected) = &self.expected_integrity {
            if expected.algorithm() != IntegrityAlgorithm::Sha512 {
                return Err(TarballError::UnsupportedIntegrityAlgorithm);
            }
            if !expected.verify_digest(&digest) {
                return Err(TarballError::IntegrityMismatch);
            }
        }
        Ok(files)
    }
}

fn extract_members<R: Read>(
    reader: R,
    transaction: &mut StoreTransaction,
) -> Result<(Vec<ExtractedFile>, R), TarballError> {
    let mut archive = tar::Archive::new(reader);
    let mut extracted = Vec::new();
    {
        let entries = archive.entries().map_err(TarballError::Io)?;
        for entry in entries {
            let mut entry = entry.map_err(TarballError::Io)?;
            let path = entry.path().map_err(TarballError::Io)?;
            let display = path.to_string_lossy().into_owned();
            validate_archive_path(&display)?;
            let entry_type = entry.header().entry_type();
            if entry_type.is_dir() {
                continue;
            }
            if !entry_type.is_file() {
                return Err(TarballError::UnsupportedEntry(display));
            }
            let mode = entry.header().mode().map_err(TarballError::Io)? & 0o777;
            let address = transaction
                .stage_reader(&mut entry)
                .map_err(TarballError::Io)?;
            extracted.push(ExtractedFile {
                path: display,
                address,
                mode,
            });
        }
    }
    Ok((extracted, archive.into_inner()))
}

struct DigestReader<R> {
    inner: R,
    hasher: Sha512,
}

impl<R> DigestReader<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            hasher: Sha512::new(),
        }
    }

    fn finish(self) -> Vec<u8> {
        self.hasher.finalize().to_vec()
    }
}

impl<R: Read> Read for DigestReader<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.inner.read(buffer)?;
        self.hasher.update(&buffer[..count]);
        Ok(count)
    }
}

/// Archive ingestion or validation failure.
#[derive(Debug, Error)]
pub enum TarballError {
    /// The archive contains an unsafe member path.
    #[error("unsafe archive member path: {0}")]
    UnsafePath(String),
    /// The archive contains an unsupported member type such as a symlink.
    #[error("unsupported archive member type: {0}")]
    UnsupportedEntry(String),
    /// The expected digest uses an unsupported streaming algorithm.
    #[error("only sha512 integrity is supported for streaming verification")]
    UnsupportedIntegrityAlgorithm,
    /// The compressed archive bytes do not match the expected digest.
    #[error("tarball integrity mismatch")]
    IntegrityMismatch,
    /// A filesystem or decoder operation failed.
    #[error("tarball I/O failure: {0}")]
    Io(#[source] io::Error),
}
