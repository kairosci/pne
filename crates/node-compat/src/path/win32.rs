//! Host-independent Windows path normalization and absolute-path checks.
//!
//! # Examples
//!
//! Use [`normalize`] to process Windows paths on non-Windows targets.
//!
//! # Errors
//!
//! The operations in this module are lexical and return no errors.
//!
//! # Panics
//!
//! The operations in this module do not panic.

/// Normalizes Windows separators, drive prefixes, and lexical dot segments.
///
/// # Examples
///
/// ```
/// assert_eq!(node_compat::path::win32::normalize(r"C:\\a\\..\\b"), r"C:\\b");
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
    let replaced = path.replace('/', "\\");
    let trailing_separator = replaced.ends_with('\\');
    let (prefix, remainder, absolute) = if let Some(unc_path) = replaced.strip_prefix("\\\\") {
        let mut segments = unc_path.split('\\');
        let server = segments.next().unwrap_or_default();
        let share = segments.next().unwrap_or_default();
        let prefix = if share.is_empty() {
            format!("\\\\{server}")
        } else {
            format!("\\\\{server}\\{share}")
        };
        let remainder = segments.collect::<Vec<_>>().join("\\");
        (prefix, remainder, true)
    } else if replaced.as_bytes().get(1) == Some(&b':') {
        let prefix = replaced[..2].to_owned();
        let remainder = replaced[2..].trim_start_matches('\\').to_owned();
        let absolute = replaced.as_bytes().get(2) == Some(&(b'\\'));
        (prefix, remainder, absolute)
    } else if replaced.starts_with('\\') {
        (
            String::new(),
            replaced.trim_start_matches('\\').to_owned(),
            true,
        )
    } else {
        (String::new(), replaced, false)
    };
    let mut segments: Vec<&str> = Vec::new();
    for segment in remainder.split('\\') {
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
    let rooted = absolute && prefix.is_empty();
    let mut normalized = prefix;
    if rooted || (absolute && !normalized.starts_with("\\\\")) {
        normalized.push('\\');
    }
    if !segments.is_empty() {
        if !normalized.is_empty() && !normalized.ends_with('\\') {
            normalized.push('\\');
        }
        normalized.push_str(&segments.join("\\"));
    }
    if normalized.is_empty() {
        normalized.push(if absolute { '\\' } else { '.' });
    }
    if trailing_separator && !normalized.ends_with('\\') {
        normalized.push('\\');
    }
    normalized
}

/// Returns whether a path has a Windows drive root or UNC root.
///
/// A drive-relative path such as `C:folder` and a root-relative path such as `\folder`
/// are not absolute, matching Node's `path.win32.isAbsolute` behavior.
///
/// # Examples
///
/// ```
/// assert!(node_compat::path::win32::is_absolute(r"C:\\folder"));
/// assert!(!node_compat::path::win32::is_absolute(r"C:folder"));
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
    let path = path.replace('/', "\\");
    path.starts_with("\\\\")
        || (path.as_bytes().get(1) == Some(&b':') && path.as_bytes().get(2) == Some(&(b'\\')))
}
