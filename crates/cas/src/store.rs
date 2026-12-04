//! Builder, configuration, and reader interfaces for the content-addressed store.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::address::ContentAddress;

/// Non-empty filesystem root for persistent CAS data.
///
/// # Examples
///
/// Construct a store root before passing it to [`StoreConfig::new`].
///
/// # Errors
///
/// Returns [`StorePathError::Empty`] when the path is empty.
///
/// # Panics
///
/// Construction and access do not panic.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StorePath(PathBuf);

impl StorePath {
    /// Validates and stores a filesystem path for CAS data.
    ///
    /// # Examples
    ///
    /// `StorePath::new(".pne-store")` creates a relative store root.
    ///
    /// # Errors
    ///
    /// Returns [`StorePathError::Empty`] for an empty path.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn new(path: impl Into<PathBuf>) -> Result<Self, StorePathError> {
        let path = path.into();
        if path.as_os_str().is_empty() {
            return Err(StorePathError::Empty);
        }
        Ok(Self(path))
    }

    /// Returns the validated path as a borrowed filesystem path.
    ///
    /// # Examples
    ///
    /// Pass `as_path()` to filesystem operations.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

/// Directory containing pnpm-style virtual package installations.
///
/// # Examples
///
/// Construct from a `node_modules` directory and request a package directory.
///
/// # Errors
///
/// Construction and package path creation reject empty or unsafe paths.
///
/// # Panics
///
/// This type's operations do not panic.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VirtualStoreDir(PathBuf);

impl VirtualStoreDir {
    /// Creates a virtual store at `<node_modules>/.pnpm`.
    ///
    /// # Examples
    ///
    /// Create a virtual store below a staged `node_modules` root.
    ///
    /// # Errors
    ///
    /// Returns [`StorePathError::Empty`] when `node_modules` is empty.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn new(node_modules: impl AsRef<Path>) -> Result<Self, StorePathError> {
        let node_modules = node_modules.as_ref();
        if node_modules.as_os_str().is_empty() {
            return Err(StorePathError::Empty);
        }
        Ok(Self(node_modules.join(".pnpm")))
    }

    /// Builds the scoped package directory for a lockfile package key.
    ///
    /// # Examples
    ///
    /// A key `demo@1.2.3` and name `demo` map below `.pnpm/demo@1.2.3/node_modules/demo`.
    ///
    /// # Errors
    ///
    /// Returns [`VirtualStorePathError`] when the key or package name contains unsafe
    /// path components.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn package_dir(
        &self,
        package_key: &str,
        package_name: &str,
    ) -> Result<PathBuf, VirtualStorePathError> {
        let package_key = package_key.strip_prefix('/').unwrap_or(package_key);
        let key_components = package_key.split('/').collect::<Vec<_>>();
        let name_components = package_name.split('/').collect::<Vec<_>>();
        if package_key.is_empty()
            || package_key.contains('\\')
            || key_components
                .iter()
                .any(|part| part.is_empty() || *part == "." || *part == "..")
            || package_name.is_empty()
            || package_name.starts_with('/')
            || package_name.contains('\\')
            || name_components
                .iter()
                .any(|part| part.is_empty() || *part == "." || *part == "..")
        {
            return Err(VirtualStorePathError::UnsafeComponent);
        }
        let encoded_key = package_key.replace('/', "+");
        Ok(self
            .0
            .join(encoded_key)
            .join("node_modules")
            .join(package_name))
    }

    /// Returns the virtual store root path.
    ///
    /// # Examples
    ///
    /// Use `as_path()` to create the directory before installing package entries.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

/// Failure to construct a filesystem store root.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum StorePathError {
    /// The supplied store path was empty.
    #[error("store path must not be empty")]
    Empty,
}

/// Failure to derive a path inside a virtual package store.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum VirtualStorePathError {
    /// A package key or name contains an unsafe path component.
    #[error("package key or name contains an unsafe path component")]
    UnsafeComponent,
}

/// A validated location and shard width for a content-addressed store.
///
/// # Examples
///
/// `StoreConfig::new(path, 2)` configures two hexadecimal shard characters.
///
/// # Errors
///
/// Construction rejects shard widths outside `1..=16`.
///
/// # Panics
///
/// Construction does not panic.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoreConfig {
    root: StorePath,
    shard_width: usize,
}

impl StoreConfig {
    /// Validates and creates a store configuration.
    ///
    /// # Examples
    ///
    /// `StoreConfig::new("store", 2)` creates a two-character shard layout.
    ///
    /// # Errors
    ///
    /// Returns [`StoreConfigError::InvalidShardWidth`] outside `1..=16`.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn new(root: impl Into<PathBuf>, shard_width: usize) -> Result<Self, StoreConfigError> {
        if !(1..=16).contains(&shard_width) {
            return Err(StoreConfigError::InvalidShardWidth(shard_width));
        }
        let root = StorePath::new(root).map_err(|_| StoreConfigError::EmptyRoot)?;
        Ok(Self { root, shard_width })
    }

    /// Creates a builder that requires an explicit shard width.
    ///
    /// # Examples
    ///
    /// Configure a root, then call [`StoreConfigBuilder::build`].
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn builder(root: impl Into<PathBuf>) -> StoreConfigBuilder {
        StoreConfigBuilder {
            root: root.into(),
            shard_width: None,
        }
    }

    /// Returns the configured store root.
    ///
    /// # Examples
    ///
    /// Read the root after creating a configuration.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn root(&self) -> &std::path::Path {
        self.root.as_path()
    }

    /// Returns the store path assigned to an address.
    ///
    /// # Examples
    ///
    /// The returned path is stable for the same configuration and address.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn path_for(&self, address: ContentAddress) -> PathBuf {
        let hex = address.to_hex();
        self.root.as_path().join(&hex[..self.shard_width]).join(hex)
    }
}

/// Builder for validated content store configuration.
///
/// # Examples
///
/// `StoreConfig::builder(path).shard_width(3).build()` creates a three-digit layout.
///
/// # Errors
///
/// Building returns [`StoreConfigError`] when the shard width is missing or invalid.
///
/// # Panics
///
/// Builder operations never panic.
#[derive(Clone, Debug)]
pub struct StoreConfigBuilder {
    root: PathBuf,
    shard_width: Option<usize>,
}

impl StoreConfigBuilder {
    /// Sets the number of leading address digits used as the shard directory.
    ///
    /// # Examples
    ///
    /// Choose a shard width between one and sixteen digits.
    ///
    /// # Errors
    ///
    /// Validation occurs when [`Self::build`] is called.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn shard_width(mut self, width: usize) -> Self {
        self.shard_width = Some(width);
        self
    }

    /// Validates and builds the content store configuration.
    ///
    /// # Examples
    ///
    /// Build a store configuration after setting optional values.
    ///
    /// # Errors
    ///
    /// Returns [`StoreConfigError::MissingShardWidth`] when no width was supplied and
    /// [`StoreConfigError::InvalidShardWidth`] when it is outside `1..=16`.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn build(self) -> Result<StoreConfig, StoreConfigError> {
        let shard_width = self
            .shard_width
            .ok_or(StoreConfigError::MissingShardWidth)?;
        StoreConfig::new(self.root, shard_width)
    }
}

/// Read-only access to committed content-addressed blobs.
///
/// # Examples
///
/// Open a committed blob by its [`ContentAddress`].
///
/// # Errors
///
/// Opening returns an I/O error when the blob is missing or inaccessible.
///
/// # Panics
///
/// Reader operations never panic.
#[derive(Clone, Debug)]
pub struct StoreReader {
    config: StoreConfig,
}

impl StoreReader {
    /// Creates a reader for a validated store configuration.
    ///
    /// # Examples
    ///
    /// Reuse a store configuration for reads and transactions.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub const fn new(config: StoreConfig) -> Self {
        Self { config }
    }

    /// Opens a committed blob for streaming reads.
    ///
    /// # Examples
    ///
    /// Pass the address returned by transaction staging.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if the content is unavailable or the configured
    /// shard width differs from the store's published layout.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn open(&self, address: ContentAddress) -> std::io::Result<File> {
        self.open_checked(address).map_err(|error| match error {
            StoreReadError::Io(error) => error,
            other => io::Error::other(other),
        })
    }

    fn open_checked(&self, address: ContentAddress) -> Result<File, StoreReadError> {
        let path = self.config.path_for(address);
        match File::open(&path) {
            Ok(file) => Ok(file),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if let Some(persisted) = self.persisted_shard_width(address)
                    && persisted != self.config.shard_width
                {
                    return Err(StoreReadError::LayoutMismatch {
                        configured: self.config.shard_width,
                        persisted,
                    });
                }
                Err(StoreReadError::Io(error))
            }
            Err(error) => Err(StoreReadError::Io(error)),
        }
    }

    fn persisted_shard_width(&self, address: ContentAddress) -> Option<usize> {
        let filename = address.to_hex();
        for entry in fs::read_dir(self.config.root()).ok()?.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if name.is_empty()
                || name.len() > 16
                || !name.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                continue;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() && entry.path().join(&filename).is_file() {
                return Some(name.len());
            }
        }
        None
    }

    /// Streams a committed blob and checks that its bytes match its content address.
    ///
    /// # Examples
    ///
    /// Verify a blob before using it as trusted package content.
    ///
    /// # Errors
    ///
    /// Returns [`StoreReadError::Io`] when the blob cannot be read and
    /// [`StoreReadError::IntegrityMismatch`] when its bytes do not match the address.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn verify(&self, address: ContentAddress) -> Result<(), StoreReadError> {
        let mut file = self.open_checked(address)?;
        let mut hasher = blake3::Hasher::new();
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            let count = file.read(&mut buffer).map_err(StoreReadError::Io)?;
            if count == 0 {
                break;
            }
            hasher.update(&buffer[..count]);
        }
        let found = ContentAddress::from_digest(*hasher.finalize().as_bytes());
        if found == address {
            Ok(())
        } else {
            Err(StoreReadError::IntegrityMismatch {
                expected: address,
                found,
            })
        }
    }
}

/// Failure while reading or verifying a committed content-addressed blob.
///
/// # Examples
///
/// Match [`Self::IntegrityMismatch`] to distinguish corrupted content from I/O failures.
///
/// # Errors
///
/// This enum describes errors returned by [`StoreReader::verify`].
///
/// # Panics
///
/// This enum cannot panic.
#[derive(Debug, thiserror::Error)]
pub enum StoreReadError {
    /// The operating system could not read the committed blob.
    #[error("could not read committed blob: {0}")]
    Io(#[source] io::Error),
    /// The configured shard width does not match the persisted store layout.
    #[error(
        "store layout uses {persisted}-character shards, but {configured}-character shards were configured"
    )]
    LayoutMismatch {
        /// Shard width supplied by the current configuration.
        configured: usize,
        /// Shard width observed from published blobs.
        persisted: usize,
    },
    /// The bytes read from storage do not match the expected address.
    #[error("blob integrity mismatch: expected {expected}, found {found}")]
    IntegrityMismatch {
        /// Address used to locate the blob.
        expected: ContentAddress,
        /// Address recomputed from its stored bytes.
        found: ContentAddress,
    },
}

/// Invalid content store configuration.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum StoreConfigError {
    /// The store root path is empty.
    #[error("store root path must not be empty")]
    EmptyRoot,
    /// No shard width was supplied to the builder.
    ///
    /// # Examples
    ///
    /// `StoreConfig::builder("store").build()` returns this error.
    ///
    /// # Errors
    ///
    /// This variant is itself a configuration error.
    ///
    /// # Panics
    ///
    /// This variant does not panic.
    #[error("a shard width must be configured explicitly")]
    MissingShardWidth,
    /// The shard width is outside the supported range.
    #[error("shard width {0} is outside 1..=16")]
    InvalidShardWidth(usize),
}
