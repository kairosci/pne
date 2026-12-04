//! Streaming HTTP fetching for package archives.
#![warn(missing_docs)]

use thiserror::Error;

/// A successful HTTP response body that can be consumed without buffering it fully.
///
/// # Examples
///
/// Pass the reader to an archive decoder or copy it to a destination file.
///
/// # Errors
///
/// Reading the body can return an I/O error after the response is opened.
///
/// # Panics
///
/// Reading this value does not panic.
pub type FetchReader = ureq::BodyReader<'static>;

/// Opens an HTTP or HTTPS resource as a streaming reader.
///
/// # Examples
///
/// `open("https://registry.example/package.tgz")` returns a reader for a successful response.
///
/// # Errors
///
/// Returns [`FetchError`] for invalid requests, transport failures, or non-success statuses.
///
/// # Panics
///
/// This function does not panic.
pub fn open(url: &str) -> Result<FetchReader, FetchError> {
    let response = ureq::get(url).call().map_err(FetchError::Request)?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(FetchError::Status(status));
    }
    Ok(response.into_body().into_reader())
}

/// Failure while opening a streamed HTTP response.
#[derive(Debug, Error)]
pub enum FetchError {
    /// The HTTP client could not parse or complete the request.
    #[error("HTTP request failed: {0}")]
    Request(#[source] ureq::Error),
    /// The server returned a non-success status code.
    #[error("HTTP server returned status {0}")]
    Status(u16),
}
