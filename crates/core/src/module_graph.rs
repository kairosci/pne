//! Module graph and Node-compatible package resolution policies.

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;
use thiserror::Error;

/// A UTF-8 module source paired with its stable identity.
///
/// # Examples
///
/// A loader returns this value after resolving and reading an import.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ModuleSource {
    /// Canonical file path or stable opaque identifier used for identity and diagnostics.
    pub path: PathBuf,
    /// Source text after host transformations such as TypeScript erasure.
    pub source: String,
    /// Language module format selected by the host loader.
    pub format: ModuleFormat,
    /// CommonJS export names inferred statically by the host loader.
    pub named_exports: Vec<String>,
}

/// Module format selected during host resolution.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ModuleFormat {
    /// ECMAScript module syntax and linking semantics.
    #[default]
    Esm,
    /// CommonJS wrapper semantics with synchronous `require`.
    CommonJs,
}

/// Loads a resolved module source for an ESM or CommonJS graph.
///
/// Implementations resolve a specifier relative to its importer, read the
/// source, and return a canonical path or stable opaque identifier. The engine
/// caches modules by that identity within each execution graph.
pub trait ModuleLoader {
    /// Resolves and loads one imported module.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic string when resolution, reading, decoding, or
    /// transformation fails.
    fn load(&mut self, referrer: &Path, specifier: &str) -> Result<ModuleSource, String>;

    /// Resolves and loads a module with its static import attributes.
    ///
    /// Loaders that do not interpret attributes can use the default behavior.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic string when resolution or loading fails.
    fn load_with_attributes(
        &mut self,
        referrer: &Path,
        specifier: &str,
        _attributes: &[(String, String)],
    ) -> Result<ModuleSource, String> {
        self.load(referrer, specifier)
    }

    /// Resolves a dependency using CommonJS `require` conditions.
    ///
    /// The default implementation delegates to [`Self::load`]. Node-aware
    /// loaders should override this method to select the `require` export
    /// condition independently from their ESM import mode.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic string when resolution or loading fails.
    fn load_for_require(
        &mut self,
        referrer: &Path,
        specifier: &str,
    ) -> Result<ModuleSource, String> {
        self.load(referrer, specifier)
    }

    /// Resolves a CommonJS specifier without loading its source.
    ///
    /// The returned path is the canonical module identity, or a stable opaque
    /// identity for a builtin. The default loads the module and returns its
    /// identity; loaders with a separate resolver should override it.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic string when resolution fails.
    fn resolve_for_require(&mut self, referrer: &Path, specifier: &str) -> Result<PathBuf, String> {
        self.load_for_require(referrer, specifier)
            .map(|source| source.path)
    }

    /// Resolves a dependency using ESM `import` conditions.
    ///
    /// The default implementation delegates to [`Self::load`]. Node-aware
    /// loaders can override this method when the active graph uses CommonJS
    /// `require` conditions.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic string when resolution or loading fails.
    fn load_for_import(
        &mut self,
        referrer: &Path,
        specifier: &str,
    ) -> Result<ModuleSource, String> {
        self.load(referrer, specifier)
    }

    /// Resolves an ESM specifier without requiring the engine to compile it.
    ///
    /// The returned path is the canonical module identity, or a stable opaque
    /// identity for a non-file module. The default loads the module and returns
    /// its identity; loaders with a separate resolver should override it.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic string when resolution fails.
    fn resolve_for_import(&mut self, referrer: &Path, specifier: &str) -> Result<PathBuf, String> {
        self.load_for_import(referrer, specifier)
            .map(|source| source.path)
    }

    /// Finds the package manifest associated with a module specifier.
    ///
    /// `base` is the containing module filename, when the specifier is not an
    /// absolute filesystem path. Loaders may return `None` when no manifest is
    /// associated with the specifier.
    fn find_package_json(
        &mut self,
        _base: Option<&Path>,
        _specifier: &str,
    ) -> Result<Option<PathBuf>, String> {
        Err("package manifest lookup is unsupported by this module loader".to_owned())
    }

    /// Resolves an ESM dependency with import attributes and `import` conditions.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic string when resolution, attribute validation, or
    /// loading fails.
    fn load_for_import_with_attributes(
        &mut self,
        referrer: &Path,
        specifier: &str,
        attributes: &[(String, String)],
    ) -> Result<ModuleSource, String> {
        self.load_with_attributes(referrer, specifier, attributes)
    }
}

/// Resolves a source specifier relative to a referrer module.
///
/// # Examples
///
/// Implementors resolve relative imports and package specifiers to module paths.
///
/// # Errors
///
/// Implementations return an error when the specifier cannot be resolved.
///
/// # Panics
///
/// Implementations should not panic.
pub trait ModuleResolver {
    /// Resolves an import specifier into an existing module path.
    ///
    /// # Examples
    ///
    /// Resolve `./helper` relative to a source file.
    ///
    /// # Errors
    ///
    /// Returns an error when the path is invalid or no matching module exists.
    ///
    /// # Panics
    ///
    /// Implementations should not panic.
    fn resolve(
        &self,
        referrer: &Path,
        specifier: &str,
    ) -> Result<PathBuf, Box<dyn std::error::Error + Send + Sync>>;
}

/// Node-style resolver for relative, package, `exports`, and `imports` specifiers.
///
/// It checks common JavaScript, TypeScript, and JSON extensions and honors the
/// selected `import` or `require` condition, followed by `node` and `default`.
///
/// # Examples
///
/// Create a resolver with `NodeModuleResolver::default()` and call [`ModuleResolver::resolve`].
///
/// # Errors
///
/// Resolution returns [`ResolutionError`] when a specifier is missing or blocked by exports.
///
/// # Panics
///
/// Resolution does not panic.
#[derive(Clone, Copy, Debug, Default)]
pub struct NodeModuleResolver {
    mode: ResolutionMode,
}

/// Conditional export mode used by module resolution.
///
/// # Examples
///
/// Select [`Self::Import`] for ESM or [`Self::Require`] for CommonJS.
///
/// # Errors
///
/// This enum has no error condition.
///
/// # Panics
///
/// This enum cannot panic.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ResolutionMode {
    /// Resolve package exports for an ESM import.
    #[default]
    Import,
    /// Resolve package exports for a CommonJS require.
    Require,
}

impl NodeModuleResolver {
    /// Creates a resolver for the selected module loading mode.
    ///
    /// # Examples
    ///
    /// Use [`ResolutionMode::Require`] to resolve CommonJS conditions.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub const fn new(mode: ResolutionMode) -> Self {
        Self { mode }
    }

    /// Resolves a specifier and preserves structured resolution errors.
    ///
    /// # Examples
    ///
    /// Call with the importing file path and source specifier.
    ///
    /// # Errors
    ///
    /// Returns [`ResolutionError`] for missing modules, invalid manifests, and blocked exports.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn resolve_path(
        &self,
        referrer: &Path,
        specifier: &str,
    ) -> Result<PathBuf, ResolutionError> {
        if specifier.starts_with('#') {
            return self.resolve_import(referrer, specifier);
        }
        if specifier.starts_with("./") || specifier.starts_with("../") || specifier.starts_with('/')
        {
            let base = referrer
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(specifier);
            return resolve_file(&base)
                .ok_or_else(|| ResolutionError::NotFound(specifier.to_owned()));
        }
        self.resolve_package(referrer, specifier)
    }

    fn resolve_import(&self, referrer: &Path, specifier: &str) -> Result<PathBuf, ResolutionError> {
        for directory in referrer
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .ancestors()
        {
            let manifest_path = directory.join("package.json");
            if !manifest_path.is_file() {
                continue;
            }
            let manifest = read_manifest(&manifest_path)?;
            if let Some(imports) = manifest.get("imports")
                && let Some(targets) = mapped_targets(imports, specifier, self.mode)
            {
                return targets
                    .iter()
                    .find_map(|target| {
                        if target.starts_with("./") {
                            resolve_target(directory, target)
                        } else if target.starts_with('#') {
                            None
                        } else {
                            self.resolve_package(&manifest_path, target).ok()
                        }
                    })
                    .ok_or_else(|| ResolutionError::NotFound(specifier.to_owned()));
            }
            return Err(ResolutionError::NotFound(specifier.to_owned()));
        }
        Err(ResolutionError::NotFound(specifier.to_owned()))
    }

    fn resolve_package(
        &self,
        referrer: &Path,
        specifier: &str,
    ) -> Result<PathBuf, ResolutionError> {
        let (package_name, subpath) = split_package_specifier(specifier)?;
        let start = referrer.parent().unwrap_or_else(|| Path::new("."));
        for directory in start.ancestors() {
            let package_root = directory.join("node_modules").join(&package_name);
            if !package_root.is_dir() {
                continue;
            }
            let manifest_path = package_root.join("package.json");
            if manifest_path.is_file() {
                let manifest = read_manifest(&manifest_path)?;
                if let Some(exports) = manifest.get("exports") {
                    let requested = if subpath.is_empty() {
                        "."
                    } else {
                        &format!("./{subpath}")
                    };
                    let targets =
                        mapped_targets(exports, requested, self.mode).ok_or_else(|| {
                            ResolutionError::BlockedExport {
                                package: package_name.clone(),
                                subpath: requested.to_owned(),
                            }
                        })?;
                    if targets.is_empty() {
                        return Err(ResolutionError::BlockedExport {
                            package: package_name.clone(),
                            subpath: requested.to_owned(),
                        });
                    }
                    return targets
                        .iter()
                        .find_map(|target| resolve_target(&package_root, target))
                        .ok_or_else(|| ResolutionError::NotFound(specifier.to_owned()));
                }
                if !subpath.is_empty() {
                    let candidate = package_root.join(&subpath);
                    return resolve_file(&candidate)
                        .ok_or_else(|| ResolutionError::NotFound(specifier.to_owned()));
                }
                if let Some(main) = manifest.get("main").and_then(Value::as_str)
                    && let Some(path) = resolve_file(&package_root.join(main))
                {
                    return Ok(path);
                }
            } else if !subpath.is_empty() {
                let candidate = package_root.join(&subpath);
                return resolve_file(&candidate)
                    .ok_or_else(|| ResolutionError::NotFound(specifier.to_owned()));
            }
            return resolve_file(&package_root.join("index"))
                .ok_or_else(|| ResolutionError::NotFound(specifier.to_owned()));
        }
        Err(ResolutionError::NotFound(specifier.to_owned()))
    }
}

impl ModuleResolver for NodeModuleResolver {
    /// Resolves a Node-style source specifier.
    ///
    /// # Examples
    ///
    /// See [`NodeModuleResolver::resolve_path`].
    ///
    /// # Errors
    ///
    /// Returns a boxed [`ResolutionError`] when lookup fails.
    ///
    /// # Panics
    ///
    /// This method never panics.
    fn resolve(
        &self,
        referrer: &Path,
        specifier: &str,
    ) -> Result<PathBuf, Box<dyn std::error::Error + Send + Sync>> {
        self.resolve_path(referrer, specifier)
            .map_err(|error| Box::new(error) as Box<dyn std::error::Error + Send + Sync>)
    }
}

fn split_package_specifier(specifier: &str) -> Result<(String, String), ResolutionError> {
    let segments = specifier.split('/').collect::<Vec<_>>();
    let package_segment_count = if specifier.starts_with('@') { 2 } else { 1 };
    if segments.len() < package_segment_count || segments.iter().any(|segment| segment.is_empty()) {
        return Err(ResolutionError::InvalidSpecifier(specifier.to_owned()));
    }
    let package_name = segments[..package_segment_count].join("/");
    let subpath = segments[package_segment_count..].join("/");
    if subpath
        .split('/')
        .any(|segment| segment == "." || segment == "..")
    {
        return Err(ResolutionError::InvalidSpecifier(specifier.to_owned()));
    }
    Ok((package_name, subpath))
}

fn read_manifest(path: &Path) -> Result<Value, ResolutionError> {
    let contents = fs::read_to_string(path).map_err(ResolutionError::Io)?;
    serde_json::from_str(&contents).map_err(|error| ResolutionError::InvalidManifest {
        path: path.to_path_buf(),
        message: error.to_string(),
    })
}

fn mapped_targets(map: &Value, requested: &str, mode: ResolutionMode) -> Option<Vec<String>> {
    let Some(entries) = map.as_object() else {
        return (requested == ".")
            .then(|| select_targets(map, mode))
            .flatten();
    };
    let contains_mapping_keys = entries
        .keys()
        .any(|key| key.starts_with('.') || key.starts_with('#'));
    if !contains_mapping_keys {
        return (requested == ".")
            .then(|| select_targets(map, mode))
            .flatten();
    }
    if let Some(value) = entries.get(requested) {
        return select_targets(value, mode);
    }
    entries
        .iter()
        .filter_map(|(pattern, value)| {
            let (prefix, suffix) = pattern.split_once('*')?;
            if !requested.starts_with(prefix) || !requested.ends_with(suffix) {
                return None;
            }
            let wildcard_end = requested.len().checked_sub(suffix.len())?;
            let wildcard = requested.get(prefix.len()..wildcard_end)?;
            select_targets(value, mode).map(|targets| {
                (
                    prefix.len(),
                    pattern.len(),
                    targets
                        .into_iter()
                        .map(|target| target.replace('*', wildcard))
                        .collect(),
                )
            })
        })
        .max_by_key(|(prefix_length, pattern_length, _)| (*prefix_length, *pattern_length))
        .map(|(_, _, targets)| targets)
}

fn select_targets(value: &Value, mode: ResolutionMode) -> Option<Vec<String>> {
    if let Some(target) = value.as_str() {
        return Some(vec![target.to_owned()]);
    }
    if let Some(targets) = value.as_array() {
        let selected = targets
            .iter()
            .filter_map(|target| select_targets(target, mode))
            .flatten()
            .collect::<Vec<_>>();
        return (!selected.is_empty()).then_some(selected);
    }
    let conditions = value.as_object()?;
    let mode_condition = match mode {
        ResolutionMode::Import => "import",
        ResolutionMode::Require => "require",
    };
    conditions
        .iter()
        .find(|(condition, _)| [mode_condition, "node", "default"].contains(&condition.as_str()))
        .map(|(_, target)| select_targets(target, mode).unwrap_or_default())
}

fn resolve_target(package_root: &Path, target: &str) -> Option<PathBuf> {
    if !target.starts_with("./")
        || Path::new(target).components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return None;
    }
    let resolved = package_root.join(target);
    if !resolved.is_file() {
        return None;
    }
    let package_root = fs::canonicalize(package_root).ok()?;
    let resolved_identity = fs::canonicalize(&resolved).ok()?;
    resolved_identity
        .starts_with(package_root)
        .then_some(resolved)
}

fn resolve_file(path: &Path) -> Option<PathBuf> {
    resolve_file_with_seen(path, &mut HashSet::new())
}

fn resolve_file_with_seen(path: &Path, seen: &mut HashSet<PathBuf>) -> Option<PathBuf> {
    let mut candidates = vec![path.to_path_buf()];
    for extension in ["js", "mjs", "cjs", "json", "ts", "mts", "cts", "jsx", "tsx"] {
        candidates.push(path.with_extension(extension));
    }
    for candidate in candidates {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if path.is_dir() {
        let identity = match fs::canonicalize(path) {
            Ok(canonical) => canonical,
            Err(_) => path.to_path_buf(),
        };
        if !seen.insert(identity) {
            return None;
        }
        let manifest_path = path.join("package.json");
        if manifest_path.is_file()
            && let Ok(manifest) = read_manifest(&manifest_path)
            && let Some(main) = manifest.get("main").and_then(Value::as_str)
            && let Some(resolved) = resolve_file_with_seen(&path.join(main), seen)
        {
            return Some(resolved);
        }
        return resolve_file_with_seen(&path.join("index"), seen);
    }
    None
}

/// Failure to resolve a module specifier.
#[derive(Debug, Error)]
pub enum ResolutionError {
    /// The requested module could not be found.
    #[error("module not found: {0}")]
    NotFound(String),
    /// The requested package path is not exported by its package.
    #[error("package {package} does not export {subpath}")]
    BlockedExport {
        /// Package that rejected the requested subpath.
        package: String,
        /// Subpath that was not exposed.
        subpath: String,
    },
    /// The specifier has an invalid package or path structure.
    #[error("invalid module specifier: {0}")]
    InvalidSpecifier(String),
    /// A package manifest could not be parsed.
    #[error("invalid package manifest at {path}: {message}")]
    InvalidManifest {
        /// Path to the invalid package manifest.
        path: PathBuf,
        /// Parser message describing the invalid JSON.
        message: String,
    },
    /// A filesystem lookup failed.
    #[error("module filesystem error: {0}")]
    Io(#[source] std::io::Error),
}
