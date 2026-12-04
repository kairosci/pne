//! Node-compatible lexical path operations.

use std::path::{Component, Path, PathBuf};

/// POSIX path operations independent of the host operating system.
///
/// # Examples
///
/// Use [`posix::normalize`] to normalize a POSIX path on any target.
///
/// # Errors
///
/// This module's path operations are lexical and have no error condition.
///
/// # Panics
///
/// This module's path operations do not panic.
pub mod posix;

/// Windows path operations independent of the host operating system.
///
/// # Examples
///
/// Use [`win32::is_absolute`] to check Windows paths on any target.
///
/// # Errors
///
/// This module's path operations are lexical and have no error condition.
///
/// # Panics
///
/// This module's path operations do not panic.
pub mod win32;

/// Joins path segments using the host platform's path rules.
///
/// # Examples
///
/// On Unix, join(["node_modules", "pkg"]) returns node_modules/pkg.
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
    let mut result = PathBuf::new();
    for part in parts {
        for component in Path::new(part.as_ref()).components() {
            match component {
                Component::CurDir => {}
                Component::ParentDir => match result.components().next_back() {
                    Some(Component::Normal(_)) => {
                        result.pop();
                    }
                    Some(Component::RootDir | Component::Prefix(_)) => {}
                    _ => result.push(".."),
                },
                Component::RootDir => {
                    if result.as_os_str().is_empty() {
                        result.push(std::path::MAIN_SEPARATOR.to_string());
                    }
                    #[cfg(windows)]
                    if result
                        .components()
                        .any(|entry| matches!(entry, Component::Prefix(_)))
                    {
                        result.push(std::path::MAIN_SEPARATOR.to_string());
                    }
                }
                Component::Prefix(prefix) => result.push(prefix.as_os_str()),
                Component::Normal(segment) => result.push(segment),
            }
        }
    }
    if result.as_os_str().is_empty() {
        ".".to_owned()
    } else {
        result.to_string_lossy().into_owned()
    }
}

/// Normalizes a path without resolving it against the current directory.
///
/// # Examples
///
/// normalize("a/../b") returns b.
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
    let normalized = join([path]);
    let has_trailing_separator = path.ends_with(['/', '\\']);
    if has_trailing_separator && !normalized.ends_with(std::path::MAIN_SEPARATOR) {
        format!("{normalized}{}", std::path::MAIN_SEPARATOR)
    } else {
        normalized
    }
}

/// Returns the final path component, optionally removing a matching suffix.
///
/// # Examples
///
/// `basename("/packages/demo.js", Some(".js"))` returns `demo`.
///
/// # Errors
///
/// This function has no error condition.
///
/// # Panics
///
/// This function does not panic.
pub fn basename(path: &str, suffix: Option<&str>) -> String {
    let name = Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    match suffix.filter(|suffix| !suffix.is_empty()) {
        Some(suffix) if name.ends_with(suffix) => name[..name.len() - suffix.len()].to_owned(),
        _ => name,
    }
}

/// Returns a path's parent directory using Node-style empty-path behavior.
///
/// # Examples
///
/// `dirname("packages/demo/index.js")` returns `packages/demo`.
///
/// # Errors
///
/// This function has no error condition.
///
/// # Panics
///
/// This function does not panic.
pub fn dirname(path: &str) -> String {
    let path = Path::new(path);
    match path.parent() {
        Some(parent) if parent.as_os_str().is_empty() => ".".to_owned(),
        Some(parent) => parent.to_string_lossy().into_owned(),
        None if path.is_absolute() => std::path::MAIN_SEPARATOR.to_string(),
        None => ".".to_owned(),
    }
}

/// Returns the final extension, including the leading dot.
///
/// A basename beginning with a single dot and containing no other dot has no extension.
///
/// # Examples
///
/// `extname("index.mjs")` returns `.mjs`, while `extname(".npmrc")` returns an empty string.
///
/// # Errors
///
/// This function has no error condition.
///
/// # Panics
///
/// This function does not panic.
pub fn extname(path: &str) -> String {
    let name = basename(path, None);
    if name == "." || name == ".." {
        return String::new();
    }
    match name.rfind('.') {
        Some(0) if !name[1..].contains('.') => String::new(),
        Some(index) => name[index..].to_owned(),
        None => String::new(),
    }
}

/// Reports whether a path is absolute under the host platform's path rules.
///
/// # Examples
///
/// `is_absolute("relative/file")` is false.
///
/// # Errors
///
/// This function has no error condition.
///
/// # Panics
///
/// This function does not panic.
pub fn is_absolute(path: &str) -> bool {
    Path::new(path).is_absolute()
}

/// Resolves path segments against a supplied current working directory.
///
/// Absolute segments reset the accumulated path; relative segments are normalized
/// lexically without filesystem access.
///
/// # Examples
///
/// Resolve `src/../index.js` against the project directory.
///
/// # Errors
///
/// This function has no error condition.
///
/// # Panics
///
/// This function does not panic.
pub fn resolve<I, S>(current_directory: &Path, parts: I) -> PathBuf
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut resolved = PathBuf::new();
    let mut absolute = false;
    for part in parts.into_iter().collect::<Vec<_>>().into_iter().rev() {
        let part = part.as_ref();
        if part.is_empty() {
            continue;
        }
        let path = Path::new(part);
        if path.is_absolute() {
            resolved = path.join(resolved);
            absolute = true;
            break;
        }
        resolved = path.join(resolved);
    }
    if !absolute {
        resolved = current_directory.join(resolved);
    }
    normalize_path(&resolved)
}

/// Computes the relative path from one location to another.
///
/// Relative inputs are resolved against the process working directory. When the paths
/// are on different roots, the absolute target path is returned.
///
/// # Examples
///
/// `relative("/project/src", "/project/test")` returns `../test` on Unix.
///
/// # Errors
///
/// Returns an I/O error when the process working directory cannot be read.
///
/// # Panics
///
/// This function does not panic.
pub fn relative(from: &Path, to: &Path) -> std::io::Result<PathBuf> {
    let current_directory = std::env::current_dir()?;
    let from_text = from.to_string_lossy().into_owned();
    let to_text = to.to_string_lossy().into_owned();
    let from_absolute = resolve(&current_directory, [from_text.as_str()]);
    let to_absolute = resolve(&current_directory, [to_text.as_str()]);
    let from_components = from_absolute.components().collect::<Vec<_>>();
    let to_components = to_absolute.components().collect::<Vec<_>>();
    let common = from_components
        .iter()
        .zip(&to_components)
        .take_while(|(left, right)| left == right)
        .count();
    if common == 0 {
        return Ok(to_absolute);
    }
    let mut relative = PathBuf::new();
    for component in from_components.iter().skip(common) {
        if matches!(component, Component::Normal(_)) {
            relative.push("..");
        }
    }
    for component in to_components.iter().skip(common) {
        if matches!(component, Component::Normal(_)) {
            relative.push(component.as_os_str());
        }
    }
    Ok(relative)
}

/// Parsed components of a path.
///
/// # Examples
///
/// Inspect [`Self::base`] and [`Self::ext`] after calling [`parse`].
///
/// # Errors
///
/// This value has no error condition.
///
/// # Panics
///
/// Accessing this value does not panic.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ParsedPath {
    /// Root component, including the root separator when present.
    pub root: String,
    /// Parent directory, empty when the path has no explicit directory.
    pub dir: String,
    /// Final path component.
    pub base: String,
    /// Final extension, including the leading dot.
    pub ext: String,
    /// Basename without its extension.
    pub name: String,
}

/// Parses a path into root, directory, basename, extension, and name components.
///
/// # Examples
///
/// `parse("src/main.mjs")` reports `main.mjs` as the basename and `.mjs` as the extension.
///
/// # Errors
///
/// This function has no error condition.
///
/// # Panics
///
/// This function does not panic.
pub fn parse(path: &str) -> ParsedPath {
    let parsed_path = Path::new(path);
    let root = root_component(parsed_path);
    let directory = dirname(path);
    let dir = if directory == "." && root.is_empty() {
        String::new()
    } else {
        directory
    };
    let base = basename(path, None);
    let ext = extname(path);
    let name = if ext.is_empty() {
        base.clone()
    } else {
        base.strip_suffix(&ext).unwrap_or(&base).to_owned()
    };
    ParsedPath {
        root,
        dir,
        base,
        ext,
        name,
    }
}

fn root_component(path: &Path) -> String {
    let mut root = String::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => root.push_str(&prefix.as_os_str().to_string_lossy()),
            Component::RootDir => root.push(std::path::MAIN_SEPARATOR),
            _ => break,
        }
    }
    root
}

/// Formats parsed path components into a path string.
///
/// A nonempty `base` takes precedence over `name` and `ext`, matching Node's formatting
/// behavior.
///
/// # Examples
///
/// ```
/// use node_compat::path::{format, parse};
/// let source = "src/main.mjs";
/// assert_eq!(format(&parse(source)), source);
/// ```
///
/// # Errors
///
/// This function has no error condition.
///
/// # Panics
///
/// This function does not panic.
pub fn format(path: &ParsedPath) -> String {
    let mut directory = if path.dir.is_empty() {
        path.root.clone()
    } else {
        path.dir.clone()
    };
    if !directory.is_empty() && !directory.ends_with('/') && !directory.ends_with('\\') {
        directory.push(std::path::MAIN_SEPARATOR);
    }
    let base = if path.base.is_empty() {
        format!("{}{}", path.name, path.ext)
    } else {
        path.base.clone()
    };
    format!("{directory}{base}")
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match normalized.components().next_back() {
                Some(Component::Normal(_)) => {
                    normalized.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                _ => normalized.push(".."),
            },
            Component::RootDir | Component::Prefix(_) | Component::Normal(_) => {
                normalized.push(component.as_os_str());
            }
        }
    }
    normalized
}
