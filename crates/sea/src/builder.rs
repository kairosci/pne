//! Collects an application directory into a payload and appends it to PNE.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::format::{MAX_DATA_BYTES, Payload, PayloadError, PayloadFile};

/// Summary of a completed self-extracting executable build.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BuildSummary {
    /// Number of application files embedded in the executable.
    pub files: usize,
    /// Number of bytes appended after the original executable.
    pub payload_bytes: u64,
}

/// Collects `entry` and its application directory and appends the payload to a
/// copy of the running PNE executable.
///
/// The application root is the nearest ancestor of the entry containing a
/// `package.json`, falling back to the entry's parent directory. The full tree
/// below that root is embedded except for VCS/build directories and the output
/// file itself. Symbolic links are skipped.
///
/// # Errors
///
/// Returns [`BuildError`] when the entry cannot be read, the application exceeds
/// payload limits, the output is the running executable, or writing fails.
pub fn build(entry: &Path, output: &Path) -> Result<BuildSummary, BuildError> {
    let payload = collect(entry, Some(output))?;
    let executable = std::env::current_exe().map_err(BuildError::Io)?;
    let output_absolute = absolute(output)?;
    let executable_absolute = absolute(&executable)?;
    if output_absolute == executable_absolute
        || (output.exists()
            && fs::canonicalize(&output_absolute).map_err(BuildError::Io)?
                == fs::canonicalize(&executable).map_err(BuildError::Io)?)
    {
        return Err(BuildError::OutputIsExecutable);
    }
    let encoded = payload.encode()?;
    if let Some(parent) = output_absolute.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(BuildError::Io)?;
    }
    fs::copy(&executable, &output_absolute).map_err(BuildError::Io)?;
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(&output_absolute)
        .map_err(BuildError::Io)?;
    file.write_all(&encoded).map_err(BuildError::Io)?;
    file.sync_all().map_err(BuildError::Io)?;
    Ok(BuildSummary {
        files: payload.file_count(),
        payload_bytes: u64::try_from(encoded.len()).unwrap_or(u64::MAX),
    })
}

/// Collects the application tree without writing an executable.
///
/// `output` is excluded from the tree when supplied.
///
/// # Errors
///
/// Returns [`BuildError`] when the entry or application files cannot be read,
/// contain non-UTF-8 names, or exceed payload limits.
pub fn collect(entry: &Path, output: Option<&Path>) -> Result<Payload, BuildError> {
    let entry = fs::canonicalize(entry).map_err(BuildError::Io)?;
    if !entry.is_file() {
        return Err(BuildError::MissingEntry(entry));
    }
    let root = application_root(&entry);
    let output_absolute = output.map(absolute).transpose()?;
    let mut files = Vec::new();
    let mut total_bytes = 0_u64;
    collect_directory(
        &root,
        &root,
        output_absolute.as_deref(),
        &mut files,
        &mut total_bytes,
    )?;
    files.sort_by(|left, right| left.path.cmp(&right.path));
    let entry_path = relative_payload_path(&root, &entry)?;
    if !files.iter().any(|file| file.path == entry_path) {
        return Err(BuildError::MissingEntry(entry));
    }
    Ok(Payload::new(entry_path, files)?)
}

fn application_root(entry: &Path) -> PathBuf {
    let start = entry.parent().unwrap_or_else(|| Path::new("."));
    for directory in start.ancestors() {
        if directory.join("package.json").is_file() {
            return directory.to_path_buf();
        }
    }
    start.to_path_buf()
}

fn collect_directory(
    root: &Path,
    directory: &Path,
    output: Option<&Path>,
    files: &mut Vec<PayloadFile>,
    total_bytes: &mut u64,
) -> Result<(), BuildError> {
    let mut entries = fs::read_dir(directory)
        .map_err(BuildError::Io)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(BuildError::Io)?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path).map_err(BuildError::Io)?;
        if metadata.file_type().is_symlink() {
            continue;
        }
        if metadata.is_dir() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if matches!(name.as_ref(), ".git" | "target" | ".pne") {
                continue;
            }
            collect_directory(root, &path, output, files, total_bytes)?;
            continue;
        }
        if !metadata.is_file() {
            continue;
        }
        if let Some(output) = output
            && absolute(&path)? == output
        {
            continue;
        }
        let len = metadata.len();
        let next_total = total_bytes.checked_add(len).ok_or(BuildError::TooLarge)?;
        if next_total > MAX_DATA_BYTES {
            return Err(BuildError::TooLarge);
        }
        let contents = fs::read(&path).map_err(BuildError::Io)?;
        let contents_len = u64::try_from(contents.len()).map_err(|_| BuildError::TooLarge)?;
        *total_bytes = total_bytes
            .checked_add(contents_len)
            .ok_or(BuildError::TooLarge)?;
        files.push(PayloadFile {
            path: relative_payload_path(root, &path)?,
            contents,
            executable: is_executable(&metadata),
        });
    }
    Ok(())
}

fn relative_payload_path(root: &Path, path: &Path) -> Result<String, BuildError> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| BuildError::PathOutsideApplication(path.to_path_buf()))?;
    let mut segments = Vec::new();
    for component in relative.components() {
        let std::path::Component::Normal(segment) = component else {
            return Err(BuildError::UnsafePath(relative.display().to_string()));
        };
        let segment = segment
            .to_str()
            .ok_or_else(|| BuildError::NonUtf8Path(relative.to_path_buf()))?;
        if segment.is_empty() || segment.contains(['/', '\\', ':']) {
            return Err(BuildError::UnsafePath(relative.display().to_string()));
        }
        segments.push(segment);
    }
    if segments.is_empty() {
        return Err(BuildError::UnsafePath(relative.display().to_string()));
    }
    Ok(segments.join("/"))
}

fn absolute(path: &Path) -> Result<PathBuf, BuildError> {
    std::path::absolute(path).map_err(BuildError::Io)
}

fn is_executable(metadata: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        false
    }
}

/// Failure while collecting an application or writing a self-extracting executable.
#[derive(Debug, thiserror::Error)]
pub enum BuildError {
    /// An application file could not be read or written.
    #[error("self-contained application build failed: {0}")]
    Io(#[source] std::io::Error),
    /// The payload envelope rejected the collected application tree.
    #[error("self-contained payload is invalid: {0}")]
    Payload(#[from] PayloadError),
    /// The selected entry does not name a regular file.
    #[error("application entry does not exist: {}", .0.display())]
    MissingEntry(PathBuf),
    /// The selected output would overwrite the running executable.
    #[error("self-contained output may not replace the running executable")]
    OutputIsExecutable,
    /// The application exceeds the payload size limit.
    #[error("self-contained application exceeds the maximum payload size")]
    TooLarge,
    /// A path is not valid UTF-8 and cannot be represented in a payload.
    #[error("application path is not valid UTF-8: {}", .0.display())]
    NonUtf8Path(PathBuf),
    /// A path contains an unsafe component.
    #[error("application path is unsafe for a payload: {0}")]
    UnsafePath(String),
    /// A collected path does not belong to the application root.
    #[error("application path is outside the application root: {}", .0.display())]
    PathOutsideApplication(PathBuf),
}
