//! URL parsing and relative resolution for Node-compatible tooling.
#![warn(missing_docs)]

use std::io;
use std::path::{Path, PathBuf};
use url::Url;

/// Parses an absolute URL or resolves a reference against an optional base URL.
///
/// # Examples
///
/// ```
/// use node_compat::url::parse;
/// let resolved = parse("../pkg.tgz", Some("https://registry.example/a/b"))?;
/// assert_eq!(resolved.as_str(), "https://registry.example/pkg.tgz");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Errors
///
/// Returns [`url::ParseError`] when the URL or base is malformed, or when a relative
/// reference has no base.
///
/// # Panics
///
/// This function does not panic.
pub fn parse(source: &str, base: Option<&str>) -> Result<Url, url::ParseError> {
    match base {
        Some(base) => Url::parse(base)?.join(source),
        None => Url::parse(source),
    }
}

/// Converts a `file:` URL to a filesystem path using platform-aware URL decoding.
///
/// # Examples
///
/// ```
/// use node_compat::url::{file_url_to_path, parse};
/// let url = parse("file:///tmp/package%20name", None)?;
/// assert_eq!(file_url_to_path(&url)?.to_string_lossy(), "/tmp/package name");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Errors
///
/// Returns [`UrlConversionError::NotFileScheme`] for a URL other than `file:` and
/// [`UrlConversionError::InvalidFileUrl`] when its authority or path cannot map to the host.
///
/// # Panics
///
/// This function never panics.
pub fn file_url_to_path(url: &Url) -> Result<PathBuf, UrlConversionError> {
    if url.scheme() != "file" {
        return Err(UrlConversionError::NotFileScheme);
    }
    url.to_file_path()
        .map_err(|()| UrlConversionError::InvalidFileUrl)
}

/// Converts a filesystem path to an absolute, percent-encoded `file:` URL.
///
/// Relative paths are resolved against the current working directory without requiring
/// the target to exist.
///
/// # Examples
///
/// ```
/// use node_compat::url::path_to_file_url;
/// let url = path_to_file_url("src/index.js")?;
/// assert_eq!(url.scheme(), "file");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// # Errors
///
/// Returns [`UrlConversionError::CurrentDirectory`] when the working directory cannot be
/// read and [`UrlConversionError::InvalidPath`] when the path cannot form a file URL.
///
/// # Panics
///
/// This function never panics.
pub fn path_to_file_url(path: impl AsRef<Path>) -> Result<Url, UrlConversionError> {
    let path = path.as_ref();
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(UrlConversionError::CurrentDirectory)?
            .join(path)
    };
    Url::from_file_path(absolute).map_err(|()| UrlConversionError::InvalidPath)
}

/// Failure while converting between file URLs and filesystem paths.
///
/// # Examples
///
/// Match [`Self::NotFileScheme`] to reject non-file URLs at a Node URL boundary.
///
/// # Errors
///
/// This type is returned by [`file_url_to_path`] and [`path_to_file_url`].
///
/// # Panics
///
/// This enum cannot panic.
#[derive(Debug, thiserror::Error)]
pub enum UrlConversionError {
    /// The URL scheme is not `file:`.
    #[error("URL scheme is not file")]
    NotFileScheme,
    /// The file URL authority or path is invalid for this host platform.
    #[error("file URL cannot be represented as a local filesystem path")]
    InvalidFileUrl,
    /// The current directory could not be read while resolving a relative path.
    #[error("could not resolve relative path against the current directory: {0}")]
    CurrentDirectory(#[source] io::Error),
    /// The supplied path cannot be represented as a file URL.
    #[error("filesystem path cannot be represented as a file URL")]
    InvalidPath,
}
