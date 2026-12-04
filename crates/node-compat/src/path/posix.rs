//! Host-independent POSIX path normalization and joining.
//!
//! # Examples
//!
//! Use [`normalize`] to resolve `.` and `..` segments without touching the filesystem.
//!
//! # Errors
//!
//! The operations in this module are lexical and return no errors.
//!
//! # Panics
//!
//! The operations in this module do not panic.

/// Normalizes a POSIX path while preserving its root and trailing separator.
///
/// # Examples
///
/// ```
/// assert_eq!(node_compat::path::posix::normalize("/a/../b/"), "/b/");
/// ```
///
/// # Errors
///
/// This function has no error condition.
///
/// # Panics
///
/// This function never panics.
pub fn normalize(path: &str) -> String {
    if path.is_empty() {
        return ".".to_owned();
    }
    let absolute = path.starts_with('/');
    let trailing_separator = path.ends_with('/');
    let mut segments = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => match segments.last() {
                Some(previous) if *previous != ".." => {
                    segments.pop();
                }
                _ if !absolute => segments.push(".."),
                _ => {}
            },
            value => segments.push(value),
        }
    }
    let mut normalized = segments.join("/");
    if absolute {
        normalized.insert(0, '/');
    }
    if normalized.is_empty() {
        normalized.push(if absolute { '/' } else { '.' });
    }
    if trailing_separator && normalized != "/" && normalized != "." {
        normalized.push('/');
    }
    normalized
}

/// Returns whether a path begins at the POSIX root.
///
/// # Examples
///
/// ```
/// assert!(node_compat::path::posix::is_absolute("/tmp/file"));
/// assert!(!node_compat::path::posix::is_absolute(r"C:\\tmp"));
/// ```
///
/// # Errors
///
/// This function has no error condition.
///
/// # Panics
///
/// This function never panics.
pub fn is_absolute(path: &str) -> bool {
    path.starts_with('/')
}

/// Joins nonempty segments using POSIX separators and normalizes the result.
///
/// # Examples
///
/// ```
/// assert_eq!(node_compat::path::posix::join(["/a", "b", "..", "c"]), "/a/c");
/// ```
///
/// # Errors
///
/// This function has no error condition.
///
/// # Panics
///
/// This function never panics.
pub fn join<I, S>(parts: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let joined = parts
        .into_iter()
        .map(|part| part.as_ref().to_owned())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("/");
    normalize(&joined)
}
