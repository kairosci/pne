//! Unit-of-work interfaces for staging and atomically publishing store mutations.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use crate::address::ContentAddress;
use crate::store::{StoreConfig, StoreReadError, StoreReader};

/// Filesystem transaction that publishes blobs atomically into a store.
///
/// # Examples
///
/// Begin a transaction, stage bytes, then commit the returned address.
///
/// # Errors
///
/// File creation, writing, or atomic publication can return an I/O error.
///
/// # Panics
///
/// This type's operations do not panic.
pub struct StoreTransaction {
    config: StoreConfig,
    staging: tempfile::TempDir,
    staged: Vec<(PathBuf, ContentAddress)>,
}

impl StoreTransaction {
    /// Creates a private staging directory for a store mutation.
    ///
    /// # Examples
    ///
    /// Call `begin` with a validated store configuration.
    ///
    /// # Errors
    ///
    /// Returns an error when the staging directory cannot be created.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn begin(config: StoreConfig) -> io::Result<Self> {
        fs::create_dir_all(config.root())?;
        let staging = tempfile::Builder::new()
            .prefix(".pne-txn-")
            .tempdir_in(config.root())?;
        Ok(Self {
            config,
            staging,
            staged: Vec::new(),
        })
    }

    /// Stages bytes and returns their BLAKE3 content address.
    ///
    /// # Examples
    ///
    /// Stage archive payload bytes before committing the transaction.
    ///
    /// # Errors
    ///
    /// Returns an error when the staged file cannot be created or written.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn stage_bytes(&mut self, bytes: &[u8]) -> io::Result<ContentAddress> {
        let mut reader = bytes;
        self.stage_reader(&mut reader)
    }

    /// Streams bytes into staging while computing their BLAKE3 content address.
    ///
    /// Repeated content in the same transaction is stored once.
    ///
    /// # Examples
    ///
    /// Pass any `Read` source, including a tar entry, to avoid buffering it in memory.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when reading the source or writing staging data fails.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn stage_reader<R: Read>(&mut self, reader: &mut R) -> io::Result<ContentAddress> {
        let mut staged = tempfile::NamedTempFile::new_in(self.staging.path())?;
        let mut hasher = blake3::Hasher::new();
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            let count = reader.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            staged.write_all(&buffer[..count])?;
            hasher.update(&buffer[..count]);
        }
        let address = ContentAddress::from_digest(*hasher.finalize().as_bytes());
        let mut permissions = staged.as_file().metadata()?.permissions();
        permissions.set_readonly(true);
        staged.as_file().set_permissions(permissions)?;
        let path = self.staging.path().join(address.to_hex());
        if !path.exists() {
            staged.persist(&path).map_err(|error| error.error)?;
            self.staged.push((path, address));
        }
        Ok(address)
    }

    /// Returns the private staged path for a content address in this transaction.
    ///
    /// The path is valid only while this transaction remains alive and is intended for
    /// preparing package links before the transaction is committed.
    ///
    /// # Examples
    ///
    /// Use the staged path as the source for a temporary package tree before publication.
    ///
    /// # Errors
    ///
    /// Returns `None` when the address was not staged by this transaction.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn staged_path(&self, address: ContentAddress) -> Option<&Path> {
        self.staged
            .iter()
            .find(|(_, staged_address)| *staged_address == address)
            .map(|(path, _)| path.as_path())
    }

    /// Discards all staged blobs so a failed unit of work cannot be committed.
    ///
    /// # Examples
    ///
    /// Abort a transaction after archive validation or extraction fails.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn abort(&mut self) {
        self.staged.clear();
    }

    /// Atomically publishes each staged blob at its content-addressed path.
    ///
    /// Existing blobs are retained and treated as successful deduplication.
    ///
    /// # Examples
    ///
    /// `commit` returns the paths associated with staged addresses.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if a directory or rename operation fails.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn commit(self) -> io::Result<Vec<PathBuf>> {
        self.commit_with(|| Ok(()))
    }

    /// Publishes staged blobs and runs a final filesystem publication step atomically.
    ///
    /// If either blob publication or the callback fails, blobs newly created by this
    /// transaction are removed. Pre-existing deduplicated blobs are retained.
    ///
    /// # Examples
    ///
    /// Publish a package directory from the callback after its content blobs are in place.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when blob publication or the callback fails.
    ///
    /// # Panics
    ///
    /// This method does not intentionally panic. A panic in the callback unwinds without
    /// running filesystem rollback.
    pub fn commit_with<F>(self, publish: F) -> io::Result<Vec<PathBuf>>
    where
        F: FnOnce() -> io::Result<()>,
    {
        let mut published = Vec::with_capacity(self.staged.len());
        let mut created = Vec::with_capacity(self.staged.len());
        let mut replaced = Vec::new();
        for (staged, address) in &self.staged {
            let destination = self.config.path_for(*address);
            let parent = destination
                .parent()
                .ok_or_else(|| io::Error::other("store path has no parent"))?;
            if let Err(error) = fs::create_dir_all(parent) {
                Self::rollback(&created, &replaced, self.config.root())?;
                return Err(error);
            }
            if destination.exists() {
                let reader = StoreReader::new(self.config.clone());
                match reader.verify(*address) {
                    Ok(()) => published.push(destination),
                    Err(StoreReadError::IntegrityMismatch { .. }) => {
                        let backup = self
                            .staging
                            .path()
                            .join(format!("backup-{}.blob", address.to_hex()));
                        if let Err(error) = fs::rename(&destination, &backup) {
                            Self::rollback(&created, &replaced, self.config.root())?;
                            return Err(error);
                        }
                        match fs::rename(staged, &destination) {
                            Ok(()) => {
                                created.push(destination.clone());
                                replaced.push((destination.clone(), backup));
                                published.push(destination);
                            }
                            Err(_error)
                                if destination.exists() && reader.verify(*address).is_ok() =>
                            {
                                published.push(destination);
                            }
                            Err(error) => {
                                fs::rename(&backup, &destination)?;
                                Self::rollback(&created, &replaced, self.config.root())?;
                                return Err(error);
                            }
                        }
                    }
                    Err(error) => {
                        Self::rollback(&created, &replaced, self.config.root())?;
                        return Err(io::Error::other(error));
                    }
                }
                continue;
            }
            match fs::rename(staged, &destination) {
                Ok(()) => {
                    created.push(destination.clone());
                    published.push(destination);
                }
                Err(_error) if destination.exists() => {
                    let reader = StoreReader::new(self.config.clone());
                    match reader.verify(*address) {
                        Ok(()) => published.push(destination),
                        Err(error) => {
                            Self::rollback(&created, &replaced, self.config.root())?;
                            return Err(io::Error::other(error));
                        }
                    }
                }
                Err(error) => {
                    Self::rollback(&created, &replaced, self.config.root())?;
                    return Err(error);
                }
            }
        }
        if let Err(error) = publish() {
            Self::rollback(&created, &replaced, self.config.root())?;
            return Err(error);
        }
        Ok(published)
    }

    fn rollback(
        paths: &[PathBuf],
        replaced: &[(PathBuf, PathBuf)],
        root: &std::path::Path,
    ) -> io::Result<()> {
        for path in paths.iter().rev() {
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        for (destination, backup) in replaced.iter().rev() {
            fs::rename(backup, destination)?;
        }
        for path in paths {
            let mut parent = path.parent();
            while let Some(directory) = parent {
                if directory == root {
                    break;
                }
                match fs::remove_dir(directory) {
                    Ok(()) => {}
                    Err(error)
                        if matches!(
                            error.kind(),
                            io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty
                        ) => {}
                    Err(error) => return Err(error),
                }
                parent = directory.parent();
            }
        }
        Ok(())
    }
}
