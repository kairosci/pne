//! Filesystem operations used by Node-compatible package tooling.
#![warn(missing_docs)]

use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use thiserror::Error;

/// Reads a complete file into memory.
///
/// # Examples
///
/// `read_file(path)` returns the file's bytes for decoding by the caller.
///
/// # Errors
///
/// Returns [`FsError::Io`] when the path cannot be opened or read.
///
/// # Panics
///
/// This function does not panic.
pub fn read_file(path: impl AsRef<Path>) -> Result<Vec<u8>, FsError> {
    let mut file = File::open(path).map_err(FsError::Io)?;
    let mut contents = Vec::new();
    file.read_to_end(&mut contents).map_err(FsError::Io)?;
    Ok(contents)
}

/// Creates or truncates a file and writes all supplied bytes.
///
/// # Examples
///
/// `write_file(path, contents)` replaces the file contents.
///
/// # Errors
///
/// Returns [`FsError::Io`] when the file cannot be created or written.
///
/// # Panics
///
/// This function does not panic.
pub fn write_file(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> Result<(), FsError> {
    let mut file = File::create(path).map_err(FsError::Io)?;
    file.write_all(contents.as_ref()).map_err(FsError::Io)
}

/// Appends bytes to a file, creating it when it does not exist.
///
/// # Examples
///
/// `append_file(path, bytes)` adds bytes after the current end of the file.
///
/// # Errors
///
/// Returns [`FsError::Io`] when the file cannot be opened or written.
///
/// # Panics
///
/// This function does not panic.
pub fn append_file(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> Result<(), FsError> {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(FsError::Io)?;
    file.write_all(contents.as_ref()).map_err(FsError::Io)
}

/// Creates a directory and all missing parent directories.
///
/// # Examples
///
/// `create_directory("cache/packages")` creates both levels when needed.
///
/// # Errors
///
/// Returns [`FsError::Io`] when a directory cannot be created.
///
/// # Panics
///
/// This function does not panic.
pub fn create_directory(path: impl AsRef<Path>) -> Result<(), FsError> {
    fs::create_dir_all(path).map_err(FsError::Io)
}

/// Creates one directory without creating missing parent directories.
///
/// # Errors
///
/// Returns [`FsError::Io`] when the directory cannot be created.
///
/// # Panics
///
/// This function does not panic.
pub fn create_directory_single(path: impl AsRef<Path>) -> Result<(), FsError> {
    fs::create_dir(path).map_err(FsError::Io)
}

/// Returns metadata for a filesystem path without following a final symbolic link.
///
/// # Examples
///
/// `metadata(path)` reports the entry's file type, size, and permissions.
///
/// # Errors
///
/// Returns [`FsError::Io`] when metadata cannot be read.
///
/// # Panics
///
/// This function does not panic.
pub fn metadata(path: impl AsRef<Path>) -> Result<Metadata, FsError> {
    fs::symlink_metadata(path).map_err(FsError::Io)
}

/// Returns metadata after following a final symbolic link.
///
/// # Errors
///
/// Returns [`FsError::Io`] when metadata cannot be read.
///
/// # Panics
///
/// This function does not panic.
pub fn metadata_follow(path: impl AsRef<Path>) -> Result<Metadata, FsError> {
    fs::metadata(path).map_err(FsError::Io)
}

/// A directory entry and its non-following type information.
///
/// # Examples
///
/// Values returned by [`read_directory`] distinguish regular files, directories, and links.
///
/// # Errors
///
/// This value has no error condition.
///
/// # Panics
///
/// Accessing this value does not panic.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectoryEntry {
    /// Entry name relative to the directory that was read.
    pub name: String,
    /// Whether the entry is a regular file.
    pub is_file: bool,
    /// Whether the entry is a directory.
    pub is_directory: bool,
    /// Whether the entry is a symbolic link.
    pub is_symlink: bool,
}

/// Reads and sorts a directory's entries without following symbolic links.
///
/// # Examples
///
/// `read_directory(path)` returns entries ordered by their lossy UTF-8 names.
///
/// # Errors
///
/// Returns [`FsError::Io`] when the directory or any entry metadata cannot be read.
///
/// # Panics
///
/// This function does not panic.
pub fn read_directory(path: impl AsRef<Path>) -> Result<Vec<DirectoryEntry>, FsError> {
    let mut entries = fs::read_dir(path)
        .map_err(FsError::Io)?
        .map(|entry| {
            let entry = entry.map_err(FsError::Io)?;
            let file_type = entry.file_type().map_err(FsError::Io)?;
            Ok(DirectoryEntry {
                name: entry.file_name().to_string_lossy().into_owned(),
                is_file: file_type.is_file(),
                is_directory: file_type.is_dir(),
                is_symlink: file_type.is_symlink(),
            })
        })
        .collect::<Result<Vec<_>, FsError>>()?;
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(entries)
}

/// Copies a file to a destination and returns the number of copied bytes.
///
/// # Examples
///
/// `copy_file(source, destination)` creates or replaces the destination file.
///
/// # Errors
///
/// Returns [`FsError::Io`] when the source cannot be read or the destination cannot be written.
///
/// # Panics
///
/// This function does not panic.
pub fn copy_file(source: impl AsRef<Path>, destination: impl AsRef<Path>) -> Result<u64, FsError> {
    fs::copy(source, destination).map_err(FsError::Io)
}

/// Reads a symbolic link's stored target path.
///
/// # Examples
///
/// `read_link(path)` returns the original relative or absolute link target.
///
/// # Errors
///
/// Returns [`FsError::Io`] when the entry is not a readable symbolic link.
///
/// # Panics
///
/// This function does not panic.
pub fn read_link(path: impl AsRef<Path>) -> Result<PathBuf, FsError> {
    fs::read_link(path).map_err(FsError::Io)
}

/// Resolves a filesystem path to its canonical absolute location.
///
/// # Examples
///
/// `canonicalize(path)` follows symbolic links and removes lexical components.
///
/// # Errors
///
/// Returns [`FsError::Io`] when any component is missing or inaccessible.
///
/// # Panics
///
/// This function does not panic.
pub fn canonicalize(path: impl AsRef<Path>) -> Result<PathBuf, FsError> {
    fs::canonicalize(path).map_err(FsError::Io)
}

/// Reads a complete file through the asynchronous filesystem interface.
///
/// # Examples
///
/// Await `read_file_async(path)` inside an executor task.
///
/// # Errors
///
/// Returns [`FsError::Io`] when the path cannot be opened or read.
///
/// # Panics
///
/// This function does not panic.
pub async fn read_file_async(path: impl AsRef<Path>) -> Result<Vec<u8>, FsError> {
    async_fs::read(path).await.map_err(FsError::Io)
}

/// Creates or truncates a file and writes bytes asynchronously.
///
/// # Examples
///
/// Await `write_file_async(path, contents)` before reading the completed file.
///
/// # Errors
///
/// Returns [`FsError::Io`] when the destination cannot be written.
///
/// # Panics
///
/// This function does not panic.
pub async fn write_file_async(
    path: impl AsRef<Path>,
    contents: impl AsRef<[u8]>,
) -> Result<(), FsError> {
    async_fs::write(path, contents).await.map_err(FsError::Io)
}

/// Creates a directory and all missing parents asynchronously.
///
/// # Examples
///
/// Await `create_directory_async(path)` before adding package files.
///
/// # Errors
///
/// Returns [`FsError::Io`] when a directory cannot be created.
///
/// # Panics
///
/// This function does not panic.
pub async fn create_directory_async(path: impl AsRef<Path>) -> Result<(), FsError> {
    async_fs::create_dir_all(path).await.map_err(FsError::Io)
}

/// Copies a file asynchronously and returns the copied byte count.
///
/// # Examples
///
/// Await `copy_file_async(source, destination)` to copy a package file.
///
/// # Errors
///
/// Returns [`FsError::Io`] when the source or destination operation fails.
///
/// # Panics
///
/// This function does not panic.
pub async fn copy_file_async(
    source: impl AsRef<Path>,
    destination: impl AsRef<Path>,
) -> Result<u64, FsError> {
    async_fs::copy(source, destination)
        .await
        .map_err(FsError::Io)
}

/// Renames a file or directory asynchronously.
///
/// # Examples
///
/// Await `rename_async(staged, destination)` to publish a staged path.
///
/// # Errors
///
/// Returns [`FsError::Io`] when the rename fails.
///
/// # Panics
///
/// This function does not panic.
pub async fn rename_async(
    source: impl AsRef<Path>,
    destination: impl AsRef<Path>,
) -> Result<(), FsError> {
    async_fs::rename(source, destination)
        .await
        .map_err(FsError::Io)
}

/// Removes a file or symbolic link asynchronously.
///
/// # Examples
///
/// Await `remove_file_async(path)` during package cleanup.
///
/// # Errors
///
/// Returns [`FsError::Io`] when the path cannot be removed.
///
/// # Panics
///
/// This function does not panic.
pub async fn remove_file_async(path: impl AsRef<Path>) -> Result<(), FsError> {
    async_fs::remove_file(path).await.map_err(FsError::Io)
}

/// Removes a directory and its contents asynchronously.
///
/// # Examples
///
/// Await `remove_directory_async(path)` to clean a temporary package tree.
///
/// # Errors
///
/// Returns [`FsError::Io`] when the directory cannot be removed.
///
/// # Panics
///
/// This function does not panic.
pub async fn remove_directory_async(path: impl AsRef<Path>) -> Result<(), FsError> {
    async_fs::remove_dir_all(path).await.map_err(FsError::Io)
}

/// Resolves a filesystem path asynchronously to its canonical absolute location.
///
/// # Examples
///
/// Await `canonicalize_async(path)` to resolve links and lexical components.
///
/// # Errors
///
/// Returns [`FsError::Io`] when a component is missing or inaccessible.
///
/// # Panics
///
/// This function does not panic.
pub async fn canonicalize_async(path: impl AsRef<Path>) -> Result<PathBuf, FsError> {
    async_fs::canonicalize(path).await.map_err(FsError::Io)
}

/// Creates a symbolic link with the requested target kind on Windows.
///
/// # Examples
///
/// Call with `target_is_directory` set to true when linking a directory on Windows.
///
/// # Errors
///
/// Returns [`FsError::Io`] when the operating system cannot create the link.
///
/// # Panics
///
/// This function does not panic.
pub fn create_symlink(
    target: impl AsRef<Path>,
    link: impl AsRef<Path>,
    target_is_directory: bool,
) -> Result<(), FsError> {
    #[cfg(unix)]
    {
        let _ = target_is_directory;
        std::os::unix::fs::symlink(target, link).map_err(FsError::Io)
    }
    #[cfg(windows)]
    {
        if target_is_directory {
            std::os::windows::fs::symlink_dir(target, link).map_err(FsError::Io)
        } else {
            std::os::windows::fs::symlink_file(target, link).map_err(FsError::Io)
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, link, target_is_directory);
        Err(FsError::Io(io::Error::new(
            io::ErrorKind::Unsupported,
            "symbolic links are unsupported on this platform",
        )))
    }
}

/// Renames a file or directory to a destination on the same filesystem.
///
/// # Examples
///
/// `rename(source, destination)` moves the filesystem entry.
///
/// # Errors
///
/// Returns [`FsError::Io`] when the source is missing or the move is unsupported.
///
/// # Panics
///
/// This function does not panic.
pub fn rename(source: impl AsRef<Path>, destination: impl AsRef<Path>) -> Result<(), FsError> {
    fs::rename(source, destination).map_err(FsError::Io)
}

/// Removes a file or symbolic link.
///
/// # Examples
///
/// `remove_file(path)` removes the named entry without following symbolic links.
///
/// # Errors
///
/// Returns [`FsError::Io`] when the path cannot be removed.
///
/// # Panics
///
/// This function does not panic.
pub fn remove_file(path: impl AsRef<Path>) -> Result<(), FsError> {
    fs::remove_file(path).map_err(FsError::Io)
}

/// Removes a directory and all of its contents.
///
/// # Examples
///
/// `remove_directory(path)` recursively removes a package staging directory.
///
/// # Errors
///
/// Returns [`FsError::Io`] when the path cannot be removed.
///
/// # Panics
///
/// This function does not panic.
pub fn remove_directory(path: impl AsRef<Path>) -> Result<(), FsError> {
    fs::remove_dir_all(path).map_err(FsError::Io)
}

/// Filesystem operation failure.
#[derive(Debug, Error)]
pub enum FsError {
    /// An operating-system filesystem operation failed.
    #[error("filesystem operation failed: {0}")]
    Io(#[source] io::Error),
}
