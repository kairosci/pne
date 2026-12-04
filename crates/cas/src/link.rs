//! Platform strategies for linking package files into projects.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

/// Strategy for materializing a store file at an installation path.
///
/// # Examples
///
/// Call `link` with a source and destination path.
///
/// # Errors
///
/// Implementations report filesystem failures as I/O errors.
///
/// # Panics
///
/// Implementations should not panic.
pub trait LinkStrategy {
    /// Creates a destination using this strategy.
    ///
    /// # Examples
    ///
    /// Pass two filesystem paths to the selected strategy.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the operation is unsupported or fails.
    ///
    /// # Panics
    ///
    /// This method should not panic.
    fn link(&self, source: &Path, destination: &Path) -> io::Result<()>;
}

/// Hard-link strategy backed by the host filesystem.
#[derive(Clone, Copy, Debug, Default)]
pub struct HardlinkStrategy;

/// Copy-on-write clone strategy using supported platform filesystem operations.
///
/// # Examples
///
/// Try reflinking before falling back to a hard link or regular copy.
///
/// # Errors
///
/// Returns an I/O error when the filesystem does not support block cloning.
///
/// # Panics
///
/// This strategy does not panic.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReflinkStrategy;

impl LinkStrategy for ReflinkStrategy {
    /// Creates a copy-on-write clone at the destination.
    ///
    /// # Examples
    ///
    /// Pass a regular source file and a new destination path.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if block cloning is unsupported or fails.
    ///
    /// # Panics
    ///
    /// This method never panics.
    fn link(&self, source: &Path, destination: &Path) -> io::Result<()> {
        reflink_copy::reflink(source, destination)
    }
}

impl LinkStrategy for HardlinkStrategy {
    /// Creates a hard link to the source file.
    ///
    /// # Examples
    ///
    /// Use this strategy on the same filesystem.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when hard links are unavailable.
    ///
    /// # Panics
    ///
    /// This method never panics.
    fn link(&self, source: &Path, destination: &Path) -> io::Result<()> {
        fs::hard_link(source, destination)
    }
}

/// Copy strategy used when filesystem links cannot be created.
#[derive(Clone, Copy, Debug, Default)]
pub struct CopyFallbackStrategy;

impl LinkStrategy for CopyFallbackStrategy {
    /// Copies source bytes to the destination.
    ///
    /// # Examples
    ///
    /// Use this as a cross-device fallback.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when reading or writing fails.
    ///
    /// # Panics
    ///
    /// This method never panics.
    fn link(&self, source: &Path, destination: &Path) -> io::Result<()> {
        let mut source_file = File::open(source)?;
        let permissions = source_file.metadata()?.permissions();
        let mut destination_file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)?;
        let copy_result = io::copy(&mut source_file, &mut destination_file)
            .and_then(|_| destination_file.flush());
        drop(destination_file);
        if let Err(error) = copy_result {
            return Err(remove_partial_destination(destination, error));
        }
        if let Err(error) = fs::set_permissions(destination, permissions) {
            return Err(remove_partial_destination(destination, error));
        }
        Ok(())
    }
}

fn remove_partial_destination(destination: &Path, original_error: io::Error) -> io::Error {
    match fs::remove_file(destination) {
        Ok(()) => original_error,
        Err(cleanup_error) if cleanup_error.kind() == io::ErrorKind::NotFound => original_error,
        Err(cleanup_error) => cleanup_error,
    }
}

/// Attempts an ordered set of linking strategies until one succeeds.
///
/// # Examples
///
/// Supply hard-link and copy strategies in preference order.
///
/// # Errors
///
/// Returns the last strategy error when all options fail.
///
/// # Panics
///
/// This function never panics.
pub fn link_with_fallback(
    source: &Path,
    destination: &Path,
    strategies: &[&dyn LinkStrategy],
) -> io::Result<()> {
    let mut last_error = None;
    for strategy in strategies {
        match strategy.link(source, destination) {
            Ok(()) => return Ok(()),
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error.unwrap_or_else(|| io::Error::other("no link strategies configured")))
}
