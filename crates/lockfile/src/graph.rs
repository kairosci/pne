//! Indexed lockfile graph and parser interfaces.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use cas::integrity::{IntegrityHash, IntegrityHashError};
use serde_json::{Map, Value};
use thiserror::Error;

/// Indexed package dependency graph parsed from a pnpm lockfile.
///
/// Unique dependency identities share a contiguous UTF-8 arena. Dependency edges store
/// identity indexes, and package or importer records store ranges into the edge table.
/// The graph borrows the original lockfile source so serialization does not retain a
/// second decoded document tree.
///
/// # Examples
///
/// Parse a lockfile string and query dependencies by package key.
///
/// # Errors
///
/// Parsing returns [`LockfileError`] when YAML is malformed or has invalid structure.
///
/// # Panics
///
/// Parsing and graph queries never panic.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LockfileGraph<'source> {
    packages: BTreeMap<String, PackageRecord>,
    importers: BTreeMap<String, Range<usize>>,
    identity_bytes: String,
    identity_ranges: Vec<Range<usize>>,
    dependency_edges: Vec<usize>,
    source: &'source str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PackageRecord {
    dependencies: Range<usize>,
    integrity: Option<IntegrityHash>,
    tarball: Option<String>,
    optional: bool,
    os: Option<Vec<String>>,
    cpu: Option<Vec<String>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ParsedPackageRecord {
    dependencies: Vec<String>,
    integrity: Option<IntegrityHash>,
    tarball: Option<String>,
    optional: bool,
    os: Option<Vec<String>>,
    cpu: Option<Vec<String>>,
}

impl<'source> LockfileGraph<'source> {
    /// Parses package nodes and dependency edges from pnpm lockfile YAML.
    ///
    /// # Examples
    ///
    /// `LockfileGraph::parse("packages: {}")` creates an empty graph.
    ///
    /// # Errors
    ///
    /// Returns [`LockfileError`] for malformed YAML or non-mapping package data.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn parse(source: &'source str) -> Result<Self, LockfileError> {
        // Large monorepo lockfiles legitimately exceed serde-saphyr's default
        // node/event budgets. Scale those two budgets with input size while
        // retaining hard caps and all other parser safeguards.
        let node_budget = source.len().saturating_mul(2).clamp(250_000, 2_000_000);
        let event_budget = source.len().saturating_mul(8).clamp(1_000_000, 4_000_000);
        let options = serde_saphyr::options! {
            budget: serde_saphyr::budget! {
                max_nodes: node_budget,
                max_events: event_budget,
            },
        };
        let document = if has_multiple_yaml_documents(source) {
            let documents: Vec<Value> = serde_saphyr::from_multiple_with_options(source, options)
                .map_err(LockfileError::Yaml)?;
            let mut documents = documents.into_iter();
            let mut document = documents
                .next()
                .unwrap_or_else(|| Value::Object(Map::new()));
            for next_document in documents {
                let Value::Object(next_fields) = next_document else {
                    return Err(LockfileError::MissingPackages);
                };
                let Value::Object(merged_fields) = &mut document else {
                    return Err(LockfileError::MissingPackages);
                };
                for (key, value) in next_fields {
                    merge_yaml_value(merged_fields.entry(key).or_insert(Value::Null), value);
                }
            }
            document
        } else {
            serde_saphyr::from_str_with_options(source, options).map_err(LockfileError::Yaml)?
        };
        let lock_packages = document
            .get("packages")
            .and_then(Value::as_object)
            .ok_or(LockfileError::MissingPackages)?;
        let mut parsed_packages = BTreeMap::new();
        for (package_key, metadata) in lock_packages {
            let mut edges = dependency_identities(metadata);
            let mut integrity = None;
            let tarball = metadata
                .get("resolution")
                .and_then(|resolution| resolution.get("tarball"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            if let Some(value) = metadata
                .get("resolution")
                .and_then(|resolution| resolution.get("integrity"))
                .and_then(Value::as_str)
            {
                integrity =
                    Some(
                        value
                            .parse()
                            .map_err(|source| LockfileError::InvalidIntegrity {
                                package: package_key.clone(),
                                source,
                            })?,
                    );
            }
            normalize_identities(&mut edges);
            parsed_packages.insert(
                package_key.clone(),
                ParsedPackageRecord {
                    dependencies: edges,
                    integrity,
                    tarball,
                    optional: optional_metadata(metadata, package_key)?.unwrap_or(false),
                    os: platform_constraint(metadata, package_key, "os")?,
                    cpu: platform_constraint(metadata, package_key, "cpu")?,
                },
            );
        }
        if let Some(snapshots) = document.get("snapshots").and_then(Value::as_object) {
            for (package_key, metadata) in snapshots {
                let base_key = package_key.split('(').next().unwrap_or(package_key);
                let inherited =
                    parsed_packages
                        .get(base_key)
                        .cloned()
                        .unwrap_or_else(|| ParsedPackageRecord {
                            dependencies: Vec::new(),
                            integrity: None,
                            tarball: None,
                            optional: false,
                            os: None,
                            cpu: None,
                        });
                let record = parsed_packages
                    .entry(package_key.clone())
                    .or_insert(inherited);
                record.dependencies.extend(dependency_identities(metadata));
                if let Some(optional) = optional_metadata(metadata, package_key)? {
                    record.optional = optional;
                }
                normalize_identities(&mut record.dependencies);
            }
        }
        let parsed_importers: BTreeMap<String, Vec<String>> = document
            .get("importers")
            .and_then(Value::as_object)
            .map(|entries| {
                entries
                    .iter()
                    .map(|(importer, metadata)| {
                        let mut dependencies = dependency_identities(metadata);
                        normalize_identities(&mut dependencies);
                        (importer.clone(), dependencies)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut identity_bytes = String::new();
        let mut identity_ranges = Vec::new();
        let mut identity_indexes = HashMap::new();
        let mut dependency_edges = Vec::new();
        let packages = parsed_packages
            .into_iter()
            .map(|(package_key, package)| {
                let dependencies = append_dependency_identities(
                    package.dependencies,
                    &mut identity_bytes,
                    &mut identity_ranges,
                    &mut identity_indexes,
                    &mut dependency_edges,
                );
                (
                    package_key,
                    PackageRecord {
                        dependencies,
                        integrity: package.integrity,
                        tarball: package.tarball,
                        optional: package.optional,
                        os: package.os,
                        cpu: package.cpu,
                    },
                )
            })
            .collect();
        let mut importers = BTreeMap::new();
        for (importer, mut dependencies) in parsed_importers {
            let range = append_dependency_identities(
                dependencies.drain(..),
                &mut identity_bytes,
                &mut identity_ranges,
                &mut identity_indexes,
                &mut dependency_edges,
            );
            importers.insert(importer, range);
        }
        Ok(Self {
            packages,
            importers,
            identity_bytes,
            identity_ranges,
            dependency_edges,
            source,
        })
    }

    /// Returns the number of package nodes in the graph.
    ///
    /// # Examples
    ///
    /// An empty package mapping has a count of zero.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn package_count(&self) -> usize {
        self.packages.len()
    }

    /// Returns the sorted dependency identities for a package key.
    ///
    /// # Examples
    ///
    /// The parser stores dependency names and version selectors as `name@version`.
    ///
    /// # Errors
    ///
    /// An unknown package key returns `None`.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn dependencies(&self, package_key: &str) -> Option<impl Iterator<Item = &str> + '_> {
        let package = self.packages.get(package_key)?;
        self.dependency_identities(package.dependencies.clone())
    }

    /// Returns dependency identities declared by a workspace importer.
    ///
    /// Values use the lockfile's dependency name and resolved version, such as
    /// `demo@1.2.3`, preserving aliases and workspace selectors from the importer.
    ///
    /// # Examples
    ///
    /// Query the project root using the importer key `.`.
    ///
    /// # Errors
    ///
    /// An unknown importer returns `None`.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn importer_dependencies(&self, importer: &str) -> Option<impl Iterator<Item = &str> + '_> {
        let range = self.importers.get(importer)?.clone();
        self.dependency_identities(range)
    }

    /// Returns every workspace importer key in deterministic sorted order.
    ///
    /// # Examples
    ///
    /// Iterate the importer paths before installing a whole workspace.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn importer_keys(&self) -> impl Iterator<Item = &str> {
        self.importers.keys().map(String::as_str)
    }

    /// Resolves an importer's dependency name to its package snapshot key.
    ///
    /// The package key returned is the identity used in pnpm's `packages` and `snapshots`
    /// sections. Both current keys such as `demo@1.2.3` and older slash-prefixed keys are
    /// supported.
    ///
    /// # Examples
    ///
    /// Resolve the root importer's `demo` dependency to `demo@1.2.3`.
    ///
    /// # Errors
    ///
    /// Returns `None` when the importer, dependency, or matching snapshot is missing.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn resolve_importer_dependency(&self, importer: &str, name: &str) -> Option<&str> {
        let dependencies = self.importer_dependencies(importer)?;
        self.resolve_dependency_identity(dependencies, name)
    }

    /// Resolves a package dependency name to its package snapshot key.
    ///
    /// # Examples
    ///
    /// Resolve `dependency` from the dependency list of `demo@1.2.3`.
    ///
    /// # Errors
    ///
    /// Returns `None` when the package, dependency, or matching snapshot is missing.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn resolve_package_dependency(&self, package_key: &str, name: &str) -> Option<&str> {
        let dependencies = self.dependencies(package_key)?;
        self.resolve_dependency_identity(dependencies, name)
    }

    /// Returns an install order for all registry packages reachable from an importer.
    ///
    /// Dependencies precede their dependents. Repeated nodes and dependency cycles are
    /// emitted once; order among siblings is deterministic by lockfile identity.
    ///
    /// # Examples
    ///
    /// Call with `.` to obtain the root project's transitive package order.
    ///
    /// # Errors
    ///
    /// Returns [`DependencyResolutionError`] when the importer or a referenced package
    /// snapshot is missing.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn install_order(&self, importer: &str) -> Result<Vec<&str>, DependencyResolutionError> {
        let dependencies = self
            .importer_dependencies(importer)
            .ok_or_else(|| DependencyResolutionError::MissingImporter(importer.to_owned()))?;
        let mut visited = HashSet::new();
        let mut ordered = Vec::new();
        for identity in dependencies {
            if is_link_identity(identity) {
                continue;
            }
            let package_key = self.package_key_for_identity(identity).ok_or_else(|| {
                DependencyResolutionError::MissingPackage {
                    parent: importer.to_owned(),
                    dependency: identity.to_owned(),
                }
            })?;
            self.visit_package(package_key, &mut visited, &mut ordered)?;
        }
        Ok(ordered)
    }

    /// Returns a package's parsed Subresource Integrity value when present.
    ///
    /// # Examples
    ///
    /// Read the stored tarball integrity before starting an installation.
    ///
    /// # Errors
    ///
    /// An unknown package key or missing lockfile field returns `None`.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn package_integrity(&self, package_key: &str) -> Option<&IntegrityHash> {
        self.packages
            .get(package_key)
            .and_then(|package| package.integrity.as_ref())
    }

    /// Returns the package archive source recorded by pnpm.
    ///
    /// The value is preserved as written and may be an HTTP(S) URL or another source
    /// string understood by the caller.
    ///
    /// # Examples
    ///
    /// Read a package's `resolution.tarball` value before fetching its archive.
    ///
    /// # Errors
    ///
    /// An unknown package key or a resolution without `tarball` returns `None`.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn package_tarball(&self, package_key: &str) -> Option<&str> {
        self.packages
            .get(package_key)
            .and_then(|package| package.tarball.as_deref())
    }

    /// Reports whether a package permits installation on the supplied OS and CPU.
    ///
    /// Lockfile `os` and `cpu` allow lists support npm's `!value` exclusion entries.
    /// A missing constraint permits every target.
    ///
    /// # Examples
    ///
    /// Use the host values from `node-compat` before materializing an optional package.
    ///
    /// # Errors
    ///
    /// Returns `None` when the package key is absent.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn package_supports_platform(
        &self,
        package_key: &str,
        operating_system: &str,
        architecture: &str,
    ) -> Option<bool> {
        let package = self.packages.get(package_key)?;
        Some(
            constraint_allows(&package.os, operating_system)
                && constraint_allows(&package.cpu, architecture),
        )
    }

    /// Reports whether a lockfile package is marked optional.
    ///
    /// # Examples
    ///
    /// Check this flag before skipping a package unsupported on the current host.
    ///
    /// # Errors
    ///
    /// Returns `None` when the package key is absent.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn package_is_optional(&self, package_key: &str) -> Option<bool> {
        self.packages
            .get(package_key)
            .map(|package| package.optional)
    }

    /// Returns a dependency-first install order for one host platform.
    ///
    /// Optional packages that reject the supplied OS or CPU are omitted along with their
    /// transitive dependencies. A required package that rejects the target returns an error.
    ///
    /// # Examples
    ///
    /// Pass the platform and architecture identifiers reported by `node-compat`.
    ///
    /// # Errors
    ///
    /// Returns [`DependencyResolutionError`] when a package reference is missing, the
    /// importer is absent, or a required package rejects the target.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn install_order_for_platform(
        &self,
        importer: &str,
        operating_system: &str,
        architecture: &str,
    ) -> Result<Vec<&str>, DependencyResolutionError> {
        let dependencies = self
            .importer_dependencies(importer)
            .ok_or_else(|| DependencyResolutionError::MissingImporter(importer.to_owned()))?;
        let mut visited = HashSet::new();
        let mut ordered = Vec::new();
        for identity in dependencies {
            if is_link_identity(identity) {
                continue;
            }
            let package_key = self.package_key_for_identity(identity).ok_or_else(|| {
                DependencyResolutionError::MissingPackage {
                    parent: importer.to_owned(),
                    dependency: identity.to_owned(),
                }
            })?;
            self.visit_package_for_platform(
                package_key,
                operating_system,
                architecture,
                &mut visited,
                &mut ordered,
            )?;
        }
        Ok(ordered)
    }

    /// Returns the original YAML source without reparsing or reformatting it.
    ///
    /// # Examples
    ///
    /// Preserve the source while passing a parsed graph to another installer stage.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn to_yaml(&self) -> String {
        self.source.to_owned()
    }

    fn resolve_dependency_identity<'a>(
        &'a self,
        mut dependencies: impl Iterator<Item = &'a str>,
        name: &str,
    ) -> Option<&'a str> {
        let prefix = format!("{name}@");
        let identity = dependencies.find(|identity| identity.starts_with(&prefix))?;
        self.package_key_for_identity(identity)
    }

    fn dependency_identities(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = &str> + '_> {
        let indexes = self.dependency_edges.get(range)?;
        Some(indexes.iter().filter_map(|index| {
            let range = self.identity_ranges.get(*index)?;
            let bytes = self.identity_bytes.as_bytes().get(range.clone())?;
            std::str::from_utf8(bytes).ok()
        }))
    }

    fn package_key_for_identity<'a>(&'a self, identity: &str) -> Option<&'a str> {
        if let Some((key, _)) = self.packages.get_key_value(identity) {
            return Some(key.as_str());
        }
        let legacy_identity = format!("/{identity}");
        if let Some((key, _)) = self.packages.get_key_value(&legacy_identity) {
            return Some(key.as_str());
        }
        if let Some(index) = identity.find("@npm:") {
            let npm_reference = &identity[index + "@npm:".len()..];
            if let Some((key, _)) = self.packages.get_key_value(npm_reference) {
                return Some(key.as_str());
            }
            let legacy_reference = format!("/{npm_reference}");
            if let Some((key, _)) = self.packages.get_key_value(&legacy_reference) {
                return Some(key.as_str());
            }
        }
        for (index, character) in identity.char_indices().skip(1) {
            if character != '@' {
                continue;
            }
            let package_reference = &identity[index + character.len_utf8()..];
            if let Some((key, _)) = self.packages.get_key_value(package_reference) {
                return Some(key.as_str());
            }
            let legacy_reference = format!("/{package_reference}");
            if let Some((key, _)) = self.packages.get_key_value(&legacy_reference) {
                return Some(key.as_str());
            }
        }
        None
    }

    fn visit_package<'a>(
        &'a self,
        package_key: &'a str,
        visited: &mut HashSet<String>,
        ordered: &mut Vec<&'a str>,
    ) -> Result<(), DependencyResolutionError> {
        if !visited.insert(package_key.to_owned()) {
            return Ok(());
        }
        let package = self.packages.get(package_key).ok_or_else(|| {
            DependencyResolutionError::MissingPackage {
                parent: package_key.to_owned(),
                dependency: package_key.to_owned(),
            }
        })?;
        let dependencies = self
            .dependency_identities(package.dependencies.clone())
            .ok_or_else(|| DependencyResolutionError::MissingPackage {
                parent: package_key.to_owned(),
                dependency: package_key.to_owned(),
            })?;
        for identity in dependencies {
            if is_link_identity(identity) {
                continue;
            }
            let dependency_key = self.package_key_for_identity(identity).ok_or_else(|| {
                DependencyResolutionError::MissingPackage {
                    parent: package_key.to_owned(),
                    dependency: identity.to_owned(),
                }
            })?;
            self.visit_package(dependency_key, visited, ordered)?;
        }
        ordered.push(package_key);
        Ok(())
    }

    fn visit_package_for_platform<'a>(
        &'a self,
        package_key: &'a str,
        operating_system: &str,
        architecture: &str,
        visited: &mut HashSet<String>,
        ordered: &mut Vec<&'a str>,
    ) -> Result<(), DependencyResolutionError> {
        if !visited.insert(package_key.to_owned()) {
            return Ok(());
        }
        let package = self.packages.get(package_key).ok_or_else(|| {
            DependencyResolutionError::MissingPackage {
                parent: package_key.to_owned(),
                dependency: package_key.to_owned(),
            }
        })?;
        let compatible = constraint_allows(&package.os, operating_system)
            && constraint_allows(&package.cpu, architecture);
        if !compatible {
            if package.optional {
                return Ok(());
            }
            return Err(DependencyResolutionError::UnsupportedPlatform {
                package: package_key.to_owned(),
                operating_system: operating_system.to_owned(),
                architecture: architecture.to_owned(),
            });
        }
        let dependencies = self
            .dependency_identities(package.dependencies.clone())
            .ok_or_else(|| DependencyResolutionError::MissingPackage {
                parent: package_key.to_owned(),
                dependency: package_key.to_owned(),
            })?;
        for identity in dependencies {
            if is_link_identity(identity) {
                continue;
            }
            let dependency_key = self.package_key_for_identity(identity).ok_or_else(|| {
                DependencyResolutionError::MissingPackage {
                    parent: package_key.to_owned(),
                    dependency: identity.to_owned(),
                }
            })?;
            self.visit_package_for_platform(
                dependency_key,
                operating_system,
                architecture,
                visited,
                ordered,
            )?;
        }
        ordered.push(package_key);
        Ok(())
    }
}

fn platform_constraint(
    metadata: &Value,
    package: &str,
    field: &str,
) -> Result<Option<Vec<String>>, LockfileError> {
    let Some(value) = metadata.get(field) else {
        return Ok(None);
    };
    if let Some(value) = value.as_str() {
        return Ok(Some(vec![value.to_owned()]));
    }
    let Some(values) = value.as_array() else {
        return Err(LockfileError::InvalidPlatformConstraint {
            package: package.to_owned(),
            field: field.to_owned(),
        });
    };
    values
        .iter()
        .map(|entry| {
            entry.as_str().map(str::to_owned).ok_or_else(|| {
                LockfileError::InvalidPlatformConstraint {
                    package: package.to_owned(),
                    field: field.to_owned(),
                }
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

fn optional_metadata(metadata: &Value, package: &str) -> Result<Option<bool>, LockfileError> {
    let Some(value) = metadata.get("optional") else {
        return Ok(None);
    };
    value
        .as_bool()
        .map(Some)
        .ok_or_else(|| LockfileError::InvalidOptionalFlag(package.to_owned()))
}

fn constraint_allows(constraint: &Option<Vec<String>>, current: &str) -> bool {
    let Some(values) = constraint else {
        return true;
    };
    let excluded = values.iter().any(|value| {
        value
            .strip_prefix('!')
            .is_some_and(|excluded| excluded == current)
    });
    let allowed_values = values
        .iter()
        .filter(|value| !value.starts_with('!'))
        .collect::<Vec<_>>();
    let included = allowed_values.is_empty()
        || allowed_values
            .iter()
            .any(|value| value.as_str() == "*" || value.as_str() == current);
    included && !excluded
}

/// A package dependency graph cannot be traversed to a complete install order.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum DependencyResolutionError {
    /// The requested workspace importer is absent from the lockfile.
    #[error("lockfile importer not found: {0}")]
    MissingImporter(String),
    /// A dependency identity has no matching package or snapshot record.
    #[error("package {parent} references missing dependency {dependency}")]
    MissingPackage {
        /// Importer or package containing the missing dependency edge.
        parent: String,
        /// Dependency identity that has no package record.
        dependency: String,
    },
    /// A required package rejects the requested operating system or CPU.
    #[error("package {package} does not support {operating_system}/{architecture}")]
    UnsupportedPlatform {
        /// Package key that rejects the target.
        package: String,
        /// Requested operating system identifier.
        operating_system: String,
        /// Requested architecture identifier.
        architecture: String,
    },
}

fn dependency_identities(metadata: &Value) -> Vec<String> {
    let mut identities = Vec::new();
    let Some(sections) = metadata.as_object() else {
        return identities;
    };
    for section in ["dependencies", "optionalDependencies", "devDependencies"] {
        let Some(entries) = sections.get(section).and_then(Value::as_object) else {
            continue;
        };
        for (name, specification) in entries {
            let version = specification
                .as_str()
                .or_else(|| specification.get("version").and_then(Value::as_str));
            if let Some(version) = version {
                identities.push(format!("{name}@{version}"));
            }
        }
    }
    identities
}

fn merge_yaml_value(target: &mut Value, incoming: Value) {
    match (target, incoming) {
        (Value::Object(target), Value::Object(incoming)) => {
            for (key, value) in incoming {
                merge_yaml_value(target.entry(key).or_insert(Value::Null), value);
            }
        }
        (target, incoming) => *target = incoming,
    }
}

fn normalize_identities(identities: &mut Vec<String>) {
    identities.sort();
    identities.dedup();
}

fn has_multiple_yaml_documents(source: &str) -> bool {
    source
        .lines()
        .any(|line| line == "---" || line.starts_with("--- ") || line.starts_with("---\t"))
}

fn append_dependency_identities(
    identities: impl IntoIterator<Item = String>,
    identity_bytes: &mut String,
    identity_ranges: &mut Vec<Range<usize>>,
    identity_indexes: &mut HashMap<String, usize>,
    dependency_edges: &mut Vec<usize>,
) -> Range<usize> {
    let start = dependency_edges.len();
    for identity in identities {
        let index = if let Some(index) = identity_indexes.get(identity.as_str()) {
            *index
        } else {
            let start = identity_bytes.len();
            identity_bytes.push_str(&identity);
            let index = identity_ranges.len();
            identity_ranges.push(start..identity_bytes.len());
            identity_indexes.insert(identity, index);
            index
        };
        dependency_edges.push(index);
    }
    start..dependency_edges.len()
}

fn is_link_identity(identity: &str) -> bool {
    identity.rfind("@link:").is_some()
}

/// Lockfile YAML or structural parsing failure.
#[derive(Debug, Error)]
pub enum LockfileError {
    /// YAML input could not be decoded.
    #[error("invalid lockfile YAML: {0}")]
    Yaml(#[source] serde_saphyr::Error),
    /// The document has no package mapping.
    #[error("lockfile document is missing a packages mapping")]
    MissingPackages,
    /// A package's integrity field is not a supported digest.
    #[error("invalid integrity for package {package}: {source}")]
    InvalidIntegrity {
        /// Package key associated with the invalid integrity.
        package: String,
        /// Error returned by the integrity parser.
        #[source]
        source: IntegrityHashError,
    },
    /// A package's `os` or `cpu` constraint has an invalid shape.
    #[error("invalid {field} platform constraint for package {package}")]
    InvalidPlatformConstraint {
        /// Package key associated with the invalid constraint.
        package: String,
        /// Lockfile field containing the invalid constraint.
        field: String,
    },
    /// A package's `optional` property is not a boolean.
    #[error("invalid optional flag for package {0}")]
    InvalidOptionalFlag(String),
}
