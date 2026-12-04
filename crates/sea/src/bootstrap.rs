//! Detects an embedded payload and exposes its files through the filesystem.

use std::fs;
use std::path::{Path, PathBuf};

use crate::format::{Payload, PayloadError};

/// A payload extracted into a private temporary directory.
pub struct ExtractedApp {
    directory: tempfile::TempDir,
    entry: PathBuf,
}

impl ExtractedApp {
    /// Returns the extracted application entry file.
    pub fn entry(&self) -> &Path {
        &self.entry
    }

    /// Returns the private extraction directory.
    pub fn directory(&self) -> &Path {
        self.directory.path()
    }
}

/// Extracts the payload embedded in the running executable, if present.
///
/// # Errors
///
/// Returns [`PayloadError`] when the executable trailer is corrupt or the
/// payload cannot be extracted.
pub fn extract_embedded() -> Result<Option<ExtractedApp>, PayloadError> {
    Payload::from_current_executable()?.map(extract).transpose()
}

/// Detects a payload appended to `executable`.
///
/// # Errors
///
/// Returns [`PayloadError`] when the executable trailer is present but invalid.
pub fn detect(executable: impl AsRef<Path>) -> Result<Option<Payload>, PayloadError> {
    Payload::read_from_path(executable)
}

/// Extracts all payload files into a fresh private temporary directory.
///
/// The returned value removes the directory when dropped. Paths are validated
/// by the payload reader and extraction never follows symbolic links.
///
/// # Errors
///
/// Returns [`PayloadError`] when a file cannot be written or the declared entry
/// is missing after extraction.
pub fn extract(payload: Payload) -> Result<ExtractedApp, PayloadError> {
    let directory = tempfile::Builder::new()
        .prefix("pne-sea-")
        .tempdir()
        .map_err(PayloadError::Io)?;
    for entry in payload.entries() {
        let path = directory.path().join(entry.path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(PayloadError::Io)?;
        }
        fs::write(&path, entry.contents).map_err(PayloadError::Io)?;
        set_permissions(&path, entry.executable)?;
    }
    let entry = directory.path().join(payload.entry_path());
    if !entry.is_file() {
        return Err(PayloadError::MissingEntry(payload.entry_path().to_owned()));
    }
    Ok(ExtractedApp { directory, entry })
}

fn set_permissions(path: &Path, executable: bool) -> Result<(), PayloadError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if executable { 0o755 } else { 0o644 };
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(PayloadError::Io)?;
    }
    #[cfg(not(unix))]
    {
        let _ = (path, executable);
    }
    Ok(())
}
