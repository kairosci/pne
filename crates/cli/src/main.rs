#![warn(missing_docs)]

//! Standalone command-line entrypoint for PNE.

mod source_transform;
mod typecheck;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::str::FromStr;

use cas::integrity::{IntegrityHash, IntegrityHashError};
use cas::link::{CopyFallbackStrategy, HardlinkStrategy, ReflinkStrategy, link_with_fallback};
use cas::store::{
    StoreConfig, StoreConfigError, StorePathError, VirtualStoreDir, VirtualStorePathError,
};
use cas::transaction::StoreTransaction;
use engine_core::module_graph::{
    ModuleFormat, ModuleLoader, ModuleSource, NodeModuleResolver, ResolutionMode,
};
use engine_core::runtime::{Running, Runtime, RuntimeBuilder, RuntimeConfigError, RuntimeError};
use lockfile::graph::{DependencyResolutionError, LockfileError, LockfileGraph};
use lockfile::package::PackageName;
use node_compat::fetcher::FetchError;
use node_compat::process::{LifecycleError, LifecycleExecutor};
use node_compat::url::UrlConversionError;
use oxc::allocator::Allocator;
use oxc::ast::ast::{
    Argument, AssignmentExpression, AssignmentTarget, CallExpression, Expression, ObjectExpression,
    ObjectPropertyKind, PropertyKey,
};
use oxc::ast_visit::{Visit, walk};
use oxc::parser::Parser;
use oxc::span::SourceType;
use tarball::{TarballError, TarballFormat, TarballStreamProcessor};
use thiserror::Error;
use v8_engine::V8Engine;

const USAGE: &str = "Usage:\n  pne install-tarball <archive.tgz|archive.tar.zst|https://...|-> <sha512-integrity> <store-dir> <package-dir>\n  pne install-locked-tarball <pnpm-lock.yaml> <package-key> <store-dir> <package-dir>\n  pne install-locked-tree <pnpm-lock.yaml> <importer> <project-dir> <store-dir>\n  pne check <file.ts|file.tsx|file.mts|file.cts>\n  Type checking uses the nearest tsconfig.json when present.\n  pne eval <source>\n  pne sea build <entry.js|entry.ts> <output-executable>\n  pne <script.js|script.cjs|script.jsx|script.ts|script.tsx|script.mts|script.cts> [args...]\n  A built executable embeds the application and runs it without the source tree.\n  Set PNE_CAS_SHARD_WIDTH to the desired hexadecimal shard width (1..=16).\n  `-` reads a gzip archive from standard input.\n  pne --help\n  pne --version";

fn main() -> ExitCode {
    match run(std::env::args_os().skip(1)) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("pne: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: impl IntoIterator<Item = OsString>) -> Result<u8, CliError> {
    // Embedded applications run before CLI argument parsing so the invocation
    // arguments stay untouched in `process.argv`; the extraction path is never
    // injected as a script argument.
    if let Some(application) =
        sea::bootstrap::extract_embedded().map_err(|error| CliError::Sea(error.to_string()))?
    {
        return run_entry(application.entry().to_path_buf());
    }
    let arguments = arguments.into_iter().collect::<Vec<_>>();
    match arguments.first().and_then(|argument| argument.to_str()) {
        Some("--help" | "-h") => {
            println!("{USAGE}");
            Ok(0)
        }
        Some("--version" | "-V") => {
            println!("pne {}", env!("CARGO_PKG_VERSION"));
            Ok(0)
        }
        Some("install-tarball") => success_exit_code(install_tarball(&arguments[1..])),
        Some("install-locked-tarball") => {
            success_exit_code(install_locked_tarball(&arguments[1..]))
        }
        Some("install-locked-tree") => success_exit_code(install_locked_tree(&arguments[1..])),
        Some("check") => success_exit_code(check_typescript(&arguments[1..])),
        Some("eval") => eval_javascript(&arguments[1..]),
        Some("sea") => success_exit_code(sea_command(&arguments[1..])),
        Some(command) if !command.starts_with('-') => run_javascript_file(&arguments),
        None if !arguments.is_empty() => run_javascript_file(&arguments),
        _ => Err(CliError::Usage),
    }
}

fn eval_javascript(arguments: &[OsString]) -> Result<u8, CliError> {
    if arguments.len() != 1 {
        return Err(CliError::Usage);
    }
    let source = arguments[0]
        .to_str()
        .ok_or(CliError::ScriptSourceEncoding)?;
    let mut runtime = start_javascript_runtime()?;
    let referrer = std::env::current_dir()
        .map_err(CliError::Io)?
        .join("__pne_eval__.js");
    let mut loader = FileModuleLoader::new(ResolutionMode::Import);
    let result = runtime
        .execute_with_loader(source, &referrer, &mut loader)
        .map_err(CliError::Runtime)?;
    println!("{result}");
    Ok(runtime.engine_mut().exit_code())
}

fn success_exit_code(result: Result<(), CliError>) -> Result<u8, CliError> {
    result.map(|()| 0)
}

fn sea_command(arguments: &[OsString]) -> Result<(), CliError> {
    if arguments.len() != 3 || arguments[0].to_str() != Some("build") {
        return Err(CliError::Usage);
    }
    let entry = PathBuf::from(&arguments[1]);
    let output = PathBuf::from(&arguments[2]);
    let summary =
        sea::builder::build(&entry, &output).map_err(|error| CliError::Sea(error.to_string()))?;
    println!(
        "Built {} with {} files ({} payload bytes)",
        output.display(),
        summary.files,
        summary.payload_bytes
    );
    Ok(())
}

fn run_javascript_file(arguments: &[OsString]) -> Result<u8, CliError> {
    if arguments.is_empty() {
        return Err(CliError::Usage);
    }
    run_entry(PathBuf::from(&arguments[0]))
}

fn run_entry(path: PathBuf) -> Result<u8, CliError> {
    let path = fs::canonicalize(path).map_err(CliError::Io)?;
    if !is_esm_module(&path)? {
        let mut loader = FileModuleLoader::new(ResolutionMode::Require);
        let root = loader.load_file(&path)?;
        let mut runtime = start_javascript_runtime()?;
        runtime
            .execute_commonjs(root, &mut loader)
            .map_err(CliError::Runtime)?;
        Ok(runtime.engine_mut().exit_code())
    } else {
        let mut loader = FileModuleLoader::new(ResolutionMode::Import);
        let root = loader.load_file(&path)?;
        let mut runtime = start_javascript_runtime()?;
        runtime
            .execute_module(root, &mut loader)
            .map_err(CliError::Runtime)?;
        Ok(runtime.engine_mut().exit_code())
    }
}

struct FileModuleLoader {
    resolver: NodeModuleResolver,
    mode: ResolutionMode,
}

impl FileModuleLoader {
    fn new(mode: ResolutionMode) -> Self {
        Self {
            resolver: NodeModuleResolver::new(mode),
            mode,
        }
    }

    fn load_file(&self, path: &Path) -> Result<ModuleSource, CliError> {
        let path = fs::canonicalize(path).map_err(CliError::Io)?;
        let source = read_transformed_source(&path)?;
        Ok(ModuleSource {
            path,
            named_exports: if self.mode == ResolutionMode::Require {
                commonjs_named_exports(&source)
            } else {
                Vec::new()
            },
            source,
            format: if self.mode == ResolutionMode::Require {
                ModuleFormat::CommonJs
            } else {
                ModuleFormat::Esm
            },
        })
    }

    fn load_module(
        &self,
        referrer: &Path,
        specifier: &str,
        attributes: &[(String, String)],
    ) -> Result<ModuleSource, String> {
        if matches!(specifier, "node:path" | "path") {
            return builtin_module("node:path", NODE_PATH_MODULE, attributes);
        }
        if matches!(specifier, "node:os" | "os") {
            return builtin_module("node:os", NODE_OS_MODULE, attributes);
        }
        if matches!(specifier, "node:process" | "process") {
            return builtin_module("node:process", NODE_PROCESS_MODULE, attributes);
        }
        if matches!(specifier, "node:fs" | "fs") {
            return builtin_module("node:fs", NODE_FS_MODULE, attributes);
        }
        if matches!(specifier, "node:fs/promises" | "fs/promises") {
            return builtin_module("node:fs/promises", NODE_FS_PROMISES_MODULE, attributes);
        }
        if matches!(specifier, "node:events" | "events") {
            return builtin_module("node:events", NODE_EVENTS_MODULE, attributes);
        }
        if matches!(specifier, "node:assert/strict" | "assert/strict") {
            return builtin_module("node:assert/strict", NODE_ASSERT_STRICT_MODULE, attributes);
        }
        if matches!(specifier, "node:assert" | "assert") {
            return builtin_module("node:assert", NODE_ASSERT_MODULE, attributes);
        }
        if matches!(specifier, "node:util" | "util") {
            return builtin_module("node:util", NODE_UTIL_MODULE, attributes);
        }
        if matches!(specifier, "node:url" | "url") {
            return builtin_module("node:url", NODE_URL_MODULE, attributes);
        }
        if matches!(specifier, "node:crypto" | "crypto") {
            return builtin_module("node:crypto", NODE_CRYPTO_MODULE, attributes);
        }
        if matches!(specifier, "node:buffer" | "buffer") {
            return builtin_module("node:buffer", NODE_BUFFER_MODULE, attributes);
        }
        if matches!(specifier, "node:timers" | "timers") {
            return builtin_module("node:timers", NODE_TIMERS_MODULE, attributes);
        }
        if matches!(specifier, "node:timers/promises" | "timers/promises") {
            return builtin_module(
                "node:timers/promises",
                NODE_TIMERS_PROMISES_MODULE,
                attributes,
            );
        }
        if matches!(specifier, "node:module" | "module") {
            return builtin_module("node:module", NODE_MODULE_MODULE, attributes);
        }
        if specifier.starts_with("node:") {
            return Err(format!(
                "Node built-in modules are not supported: {specifier}"
            ));
        }
        let path = self
            .resolver
            .resolve_path(referrer, specifier)
            .map_err(|error| error.to_string())?;
        let is_json = path
            .extension()
            .is_some_and(|extension| extension == "json");
        if is_json {
            match self.mode {
                ResolutionMode::Import
                    if attributes == [("type".to_owned(), "json".to_owned())] => {}
                ResolutionMode::Import => {
                    return Err(
                        "JSON ESM imports require exactly `with { type: \"json\" }`".to_owned()
                    );
                }
                ResolutionMode::Require if attributes.is_empty() => {}
                ResolutionMode::Require => {
                    return Err("CommonJS JSON modules do not accept import attributes".to_owned());
                }
            }
            let path = fs::canonicalize(&path)
                .map_err(|error| format!("could not resolve JSON module path: {error}"))?;
            let source = json_module_source(&path, self.mode == ResolutionMode::Import)?;
            return Ok(ModuleSource {
                path,
                source,
                named_exports: Vec::new(),
                format: if self.mode == ResolutionMode::Require {
                    ModuleFormat::CommonJs
                } else {
                    ModuleFormat::Esm
                },
            });
        }
        let is_text = path.extension().is_some_and(|extension| extension == "txt");
        if is_text {
            if self.mode != ResolutionMode::Import {
                return Err("text modules require ESM import".to_owned());
            }
            if attributes != [("type".to_owned(), "text".to_owned())] {
                return Err("text ESM imports require exactly `with { type: \"text\" }`".to_owned());
            }
            let path = fs::canonicalize(&path)
                .map_err(|error| format!("could not resolve text module path: {error}"))?;
            let source = text_module_source(&path)?;
            return Ok(ModuleSource {
                path,
                source,
                named_exports: Vec::new(),
                format: ModuleFormat::Esm,
            });
        }
        if !attributes.is_empty() {
            return Err(format!(
                "import attributes are unsupported for {specifier:?}"
            ));
        }
        let format = match self.mode {
            ResolutionMode::Import => {
                if is_esm_module(&path).map_err(|error| error.to_string())? {
                    ModuleFormat::Esm
                } else if is_commonjs_module(&path).map_err(|error| error.to_string())? {
                    ModuleFormat::CommonJs
                } else {
                    return Err(format!("module format is unsupported: {}", path.display()));
                }
            }
            ResolutionMode::Require => {
                if is_commonjs_module(&path).map_err(|error| error.to_string())? {
                    ModuleFormat::CommonJs
                } else if is_esm_module(&path).map_err(|error| error.to_string())? {
                    ModuleFormat::Esm
                } else {
                    return Err(format!(
                        "module format is unsupported for require: {}",
                        path.display()
                    ));
                }
            }
        };
        let module = self.load_file(&path).map_err(|error| error.to_string())?;
        Ok(ModuleSource {
            format,
            named_exports: if format == ModuleFormat::CommonJs {
                commonjs_named_exports(&module.source)
            } else {
                Vec::new()
            },
            ..module
        })
    }
}

impl ModuleLoader for FileModuleLoader {
    fn load(&mut self, referrer: &Path, specifier: &str) -> Result<ModuleSource, String> {
        self.load_module(referrer, specifier, &[])
    }

    fn load_with_attributes(
        &mut self,
        referrer: &Path,
        specifier: &str,
        attributes: &[(String, String)],
    ) -> Result<ModuleSource, String> {
        self.load_module(referrer, specifier, attributes)
    }

    fn load_for_require(
        &mut self,
        referrer: &Path,
        specifier: &str,
    ) -> Result<ModuleSource, String> {
        FileModuleLoader::new(ResolutionMode::Require).load_module(referrer, specifier, &[])
    }

    fn resolve_for_require(&mut self, referrer: &Path, specifier: &str) -> Result<PathBuf, String> {
        let builtin = match specifier {
            "module" | "node:module" => Some("module"),
            "path" | "node:path" => Some("path"),
            "os" | "node:os" => Some("os"),
            "process" | "node:process" => Some("process"),
            "fs" | "node:fs" => Some("fs"),
            "fs/promises" | "node:fs/promises" => Some("fs/promises"),
            "events" | "node:events" => Some("events"),
            "assert" | "node:assert" => Some("assert"),
            "assert/strict" | "node:assert/strict" => Some("assert/strict"),
            "util" | "node:util" => Some("util"),
            "url" | "node:url" => Some("url"),
            "crypto" | "node:crypto" => Some("crypto"),
            "buffer" | "node:buffer" => Some("buffer"),
            "timers" | "node:timers" => Some("timers"),
            "timers/promises" | "node:timers/promises" => Some("timers/promises"),
            _ => None,
        };
        if let Some(builtin) = builtin {
            return Ok(PathBuf::from(format!("builtin:///node:{builtin}")));
        }
        let path = FileModuleLoader::new(ResolutionMode::Require)
            .resolver
            .resolve_path(referrer, specifier)
            .map_err(|error| error.to_string())?;
        fs::canonicalize(path).map_err(|error| format!("could not resolve module path: {error}"))
    }

    fn load_for_import(
        &mut self,
        referrer: &Path,
        specifier: &str,
    ) -> Result<ModuleSource, String> {
        FileModuleLoader::new(ResolutionMode::Import).load_module(referrer, specifier, &[])
    }

    fn resolve_for_import(&mut self, referrer: &Path, specifier: &str) -> Result<PathBuf, String> {
        let builtin = match specifier {
            "path" | "node:path" => Some("path"),
            "os" | "node:os" => Some("os"),
            "process" | "node:process" => Some("process"),
            "fs" | "node:fs" => Some("fs"),
            "fs/promises" | "node:fs/promises" => Some("fs/promises"),
            "events" | "node:events" => Some("events"),
            "assert" | "node:assert" => Some("assert"),
            "assert/strict" | "node:assert/strict" => Some("assert/strict"),
            "util" | "node:util" => Some("util"),
            "url" | "node:url" => Some("url"),
            "crypto" | "node:crypto" => Some("crypto"),
            "buffer" | "node:buffer" => Some("buffer"),
            "timers" | "node:timers" => Some("timers"),
            "timers/promises" | "node:timers/promises" => Some("timers/promises"),
            "module" | "node:module" => Some("module"),
            _ => None,
        };
        if let Some(builtin) = builtin {
            return Ok(PathBuf::from(format!("builtin:///node:{builtin}")));
        }
        FileModuleLoader::new(ResolutionMode::Import)
            .resolver
            .resolve_path(referrer, specifier)
            .map_err(|error| error.to_string())
    }

    fn load_for_import_with_attributes(
        &mut self,
        referrer: &Path,
        specifier: &str,
        attributes: &[(String, String)],
    ) -> Result<ModuleSource, String> {
        FileModuleLoader::new(ResolutionMode::Import).load_module(referrer, specifier, attributes)
    }

    fn find_package_json(
        &mut self,
        base: Option<&Path>,
        specifier: &str,
    ) -> Result<Option<PathBuf>, String> {
        let target = Path::new(specifier);
        if target.is_absolute() {
            return Ok(nearest_package_manifest(target));
        }
        let Some(base) = base else {
            return Err("module.findPackageJSON requires an absolute specifier or base".to_owned());
        };
        if specifier.starts_with("./") || specifier.starts_with("../") {
            let target = base
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(specifier);
            return Ok(nearest_package_manifest(&target));
        }
        if specifier.starts_with('#') {
            return Ok(None);
        }
        let resolved = match NodeModuleResolver::new(self.mode).resolve_path(base, specifier) {
            Ok(path) => path,
            Err(_) => return Ok(None),
        };
        let package_name = if specifier.starts_with('@') {
            specifier.split('/').take(2).collect::<Vec<_>>().join("/")
        } else {
            specifier.split('/').next().unwrap_or(specifier).to_owned()
        };
        for directory in resolved.ancestors() {
            let manifest = directory.join("package.json");
            let Ok(contents) = fs::read_to_string(&manifest) else {
                continue;
            };
            let Ok(value) = serde_json::from_str::<serde_json::Value>(&contents) else {
                continue;
            };
            if value.get("name").and_then(serde_json::Value::as_str) == Some(package_name.as_str())
            {
                return Ok(Some(manifest));
            }
        }
        Ok(None)
    }
}

fn nearest_package_manifest(path: &Path) -> Option<PathBuf> {
    let start = if path.is_dir() { path } else { path.parent()? };
    start
        .ancestors()
        .map(|directory| directory.join("package.json"))
        .find(|manifest| manifest.is_file())
}

fn is_commonjs_module(path: &Path) -> Result<bool, CliError> {
    match path.extension().and_then(std::ffi::OsStr::to_str) {
        Some("cjs" | "cts" | "json") => Ok(true),
        Some("js" | "ts") => Ok(!package_is_module(path)?),
        _ => Ok(false),
    }
}

fn commonjs_named_exports(source: &str) -> Vec<String> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::cjs()).parse();
    if !parsed.diagnostics.is_empty() {
        return Vec::new();
    }
    let mut visitor = CommonJsExportVisitor::default();
    visitor.visit_program(&parsed.program);
    visitor.names.into_iter().collect()
}

#[derive(Default)]
struct CommonJsExportVisitor {
    names: std::collections::BTreeSet<String>,
}

impl<'a> Visit<'a> for CommonJsExportVisitor {
    fn visit_assignment_expression(&mut self, expression: &AssignmentExpression<'a>) {
        let target = match &expression.left {
            AssignmentTarget::StaticMemberExpression(member) => {
                Some((&member.object, member.property.name.as_str()))
            }
            AssignmentTarget::ComputedMemberExpression(member) => match &member.expression {
                Expression::StringLiteral(property) => {
                    property.value.as_str().map(|name| (&member.object, name))
                }
                _ => None,
            },
            _ => None,
        };
        if let Some((object, property)) = target {
            if is_identifier(object, "exports") || is_module_exports(object) {
                self.insert_name(property);
            } else if is_identifier(object, "module")
                && property == "exports"
                && let Expression::ObjectExpression(object) = &expression.right
            {
                self.visit_export_object(object);
            }
        }
        walk::walk_assignment_expression(self, expression);
    }

    fn visit_call_expression(&mut self, expression: &CallExpression<'a>) {
        if is_static_member(&expression.callee, "Object", "defineProperty")
            && expression.arguments.len() >= 2
            && (argument_is_identifier(&expression.arguments[0], "exports")
                || argument_is_module_exports(&expression.arguments[0]))
            && let Some(name) = argument_string(&expression.arguments[1])
        {
            self.insert_name(name);
        }
        if is_static_member(&expression.callee, "Object", "assign")
            && expression.arguments.len() >= 2
            && (argument_is_identifier(&expression.arguments[0], "exports")
                || argument_is_module_exports(&expression.arguments[0]))
        {
            for argument in expression.arguments.iter().skip(1) {
                if let Argument::ObjectExpression(object) = argument {
                    self.visit_export_object(object);
                }
            }
        }
        if is_static_member(&expression.callee, "Object", "defineProperties")
            && expression.arguments.len() >= 2
            && (argument_is_identifier(&expression.arguments[0], "exports")
                || argument_is_module_exports(&expression.arguments[0]))
            && let Argument::ObjectExpression(descriptors) = &expression.arguments[1]
        {
            self.visit_export_object(descriptors);
        }
        walk::walk_call_expression(self, expression);
    }
}

impl CommonJsExportVisitor {
    fn insert_name(&mut self, name: &str) {
        if is_export_identifier(name) && name != "default" && name != "__esModule" {
            self.names.insert(name.to_owned());
        }
    }

    fn visit_export_object(&mut self, object: &ObjectExpression<'_>) {
        for property in &object.properties {
            if let ObjectPropertyKind::ObjectProperty(property) = property {
                let name = match &property.key {
                    PropertyKey::StaticIdentifier(identifier) => identifier.name.as_str(),
                    PropertyKey::StringLiteral(string) => {
                        let Some(name) = string.value.as_str() else {
                            continue;
                        };
                        name
                    }
                    PropertyKey::Identifier(identifier) if !property.computed => {
                        identifier.name.as_str()
                    }
                    _ => continue,
                };
                self.insert_name(name);
            }
        }
    }
}

fn is_identifier(expression: &Expression<'_>, expected: &str) -> bool {
    matches!(expression, Expression::Identifier(identifier) if identifier.name.as_str() == expected)
}

fn is_module_exports(expression: &Expression<'_>) -> bool {
    matches!(expression, Expression::StaticMemberExpression(member)
        if is_identifier(&member.object, "module") && member.property.name.as_str() == "exports")
}

fn is_static_member(expression: &Expression<'_>, object: &str, property: &str) -> bool {
    matches!(expression, Expression::StaticMemberExpression(member)
        if is_identifier(&member.object, object) && member.property.name.as_str() == property)
}

fn argument_is_identifier(argument: &Argument<'_>, expected: &str) -> bool {
    matches!(argument, Argument::Identifier(identifier) if identifier.name.as_str() == expected)
}

fn argument_is_module_exports(argument: &Argument<'_>) -> bool {
    matches!(argument, Argument::StaticMemberExpression(member)
        if is_identifier(&member.object, "module") && member.property.name.as_str() == "exports")
}

fn argument_string<'a>(argument: &'a Argument<'a>) -> Option<&'a str> {
    match argument {
        Argument::StringLiteral(string) => string.value.as_str(),
        _ => None,
    }
}

fn is_export_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first == '$' || first == '_' || first.is_ascii_alphabetic())
        && chars.all(|character| {
            character == '$' || character == '_' || character.is_ascii_alphanumeric()
        })
}

fn builtin_module(
    identity: &str,
    source: &str,
    attributes: &[(String, String)],
) -> Result<ModuleSource, String> {
    if !attributes.is_empty() {
        return Err(format!("import attributes are unsupported for {identity}"));
    }
    Ok(ModuleSource {
        path: PathBuf::from(format!("builtin:///{identity}")),
        source: source.to_owned(),
        format: ModuleFormat::Esm,
        named_exports: Vec::new(),
    })
}

fn json_module_source(path: &Path, esm: bool) -> Result<String, String> {
    let source = fs::read_to_string(path)
        .map_err(|error| format!("could not read JSON module {}: {error}", path.display()))?;
    let value: serde_json::Value = serde_json::from_str(&source)
        .map_err(|error| format!("invalid JSON module {}: {error}", path.display()))?;
    let value = serde_json::to_string(&value)
        .map_err(|error| format!("could not encode JSON module {}: {error}", path.display()))?;
    let path_literal = serde_json::to_string(&path.to_string_lossy()).map_err(|error| {
        format!(
            "could not encode JSON module path {}: {error}",
            path.display()
        )
    })?;
    let value_literal = serde_json::to_string(&value)
        .map_err(|error| format!("could not encode JSON module {}: {error}", path.display()))?;
    let value_literal = serde_json::to_string(&value_literal)
        .map_err(|error| format!("could not encode JSON module {}: {error}", path.display()))?;
    let cached_value = format!(
        "const cache = globalThis.__pneJsonModuleCache; const key = {path_literal}; const json = key in cache ? cache[key] : (cache[key] = JSON.parse({value_literal}));"
    );
    if esm {
        Ok(format!("{cached_value} export default json;"))
    } else {
        Ok(format!("{cached_value} module.exports = json;"))
    }
}

fn text_module_source(path: &Path) -> Result<String, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("could not read text module {}: {error}", path.display()))?;
    let value = serde_json::to_string(&text)
        .map_err(|error| format!("could not encode text module {}: {error}", path.display()))?;
    Ok(format!("export default {value};"))
}

const NODE_PATH_MODULE: &str = r#"
const path = globalThis.__pnePath;
export const sep = globalThis.process.platform === "win32" ? "\\" : "/";
export const delimiter = globalThis.process.platform === "win32" ? ";" : ":";
export const join = (...parts) => path("join", ...parts);
export const normalize = value => path("normalize", value);
export const basename = (value, suffix) => path("basename", value, suffix);
export const dirname = value => path("dirname", value);
export const extname = value => path("extname", value);
export const isAbsolute = value => path("isAbsolute", value);
export const resolve = (...parts) => path("resolve", ...parts);
export const relative = (from, to) => path("relative", from, to);
export const parse = value => path("parse", value);
export const format = value => path("format", value);
export default { sep, delimiter, join, normalize, basename, dirname, extname,
  isAbsolute, resolve, relative, parse, format };
"#;

const NODE_MODULE_MODULE: &str = r#"
const api = globalThis.__pneModuleApi;
export const createRequire = api.createRequire;
export const isBuiltin = api.isBuiltin;
export const builtinModules = api.builtinModules;
export const findPackageJSON = api.findPackageJSON;
export default { createRequire, isBuiltin, builtinModules, findPackageJSON };
"#;

const NODE_OS_MODULE: &str = r#"
const os = globalThis.__pneOs;
export const EOL = os("EOL");
export const devNull = os("devNull");
export const platform = () => os("platform");
export const arch = () => os("arch");
export const machine = () => os("machine");
export const hostname = () => os("hostname");
export const type = () => os("type");
export const release = () => os("release");
export const version = () => os("version");
export const endianness = () => os("endianness");
export const tmpdir = () => os("tmpdir");
export const homedir = () => os("homedir");
export const availableParallelism = () => os("availableParallelism");
export const loadavg = () => os("loadavg");
export const freemem = () => os("freemem");
export const totalmem = () => os("totalmem");
export const uptime = () => os("uptime");
export const userInfo = () => os("userInfo");
export default { EOL, devNull, platform, arch, machine, hostname, type, endianness, tmpdir, homedir,
  availableParallelism, loadavg, freemem, totalmem, uptime, userInfo, release, version };
"#;

const NODE_PROCESS_MODULE: &str = r#"
const process = globalThis.process;
export const argv = process.argv;
export const argv0 = process.argv0;
export const arch = process.arch;
export const chdir = process.chdir;
export const cwd = process.cwd;
export const env = process.env;
export const execPath = process.execPath;
export const execArgv = process.execArgv;
export const pid = process.pid;
export const ppid = process.ppid;
export const platform = process.platform;
export const nextTick = process.nextTick;
export const uptime = process.uptime;
export const cpuUsage = process.cpuUsage;
export const availableMemory = process.availableMemory;
export const constrainedMemory = process.constrainedMemory;
export const memoryUsage = process.memoryUsage;
export const getActiveResourcesInfo = process.getActiveResourcesInfo;
export const resourceUsage = process.resourceUsage;
export const hrtime = process.hrtime;
export const getuid = process.getuid;
export const geteuid = process.geteuid;
export const getgid = process.getgid;
export const getegid = process.getegid;
export const getgroups = process.getgroups;
export default process;
"#;

const NODE_FS_MODULE: &str = r#"
import promises from "node:fs/promises";
const fs = globalThis.__pneFs;
const callback = globalThis.__pneFsCallbackFactory;
export const readFile = callback("readFile");
export const writeFile = callback("writeFile");
export const appendFile = callback("appendFile");
export const mkdir = callback("mkdir");
export const readdir = callback("readdir");
export const stat = callback("stat");
export const lstat = callback("lstat");
export const copyFile = callback("copyFile");
export const readlink = callback("readlink");
export const realpath = callback("realpath");
export const rename = callback("rename");
export const unlink = callback("unlink");
export const access = callback("access");
export const rm = callback("rm");
export const rmdir = callback("rmdir");
export const readFileSync = (path, options) => fs("readFileSync", path, options);
export const writeFileSync = (path, data, options) => fs("writeFileSync", path, data, options);
export const appendFileSync = (path, data, options) => fs("appendFileSync", path, data, options);
export const mkdirSync = (path, options) => fs("mkdirSync", path, options);
export const readdirSync = (path, options) => fs("readdirSync", path, options);
export const statSync = path => fs("statSync", path);
export const lstatSync = path => fs("lstatSync", path);
export const copyFileSync = (from, to) => fs("copyFileSync", from, to);
export const readlinkSync = path => fs("readlinkSync", path);
export const realpathSync = path => fs("realpathSync", path);
export const renameSync = (from, to) => fs("renameSync", from, to);
export const unlinkSync = path => fs("unlinkSync", path);
export const existsSync = path => fs("existsSync", path);
export { promises };
export default { readFile, writeFile, appendFile, mkdir, readdir, stat, lstat,
  copyFile, readlink, realpath, rename, unlink, access, rm, rmdir, promises,
  readFileSync, writeFileSync, appendFileSync, mkdirSync,
  readdirSync, statSync, lstatSync, copyFileSync, readlinkSync, realpathSync,
  renameSync, unlinkSync, existsSync, promises };
"#;

const NODE_FS_PROMISES_MODULE: &str = r#"
const fs = globalThis.__pneFsPromises;
const encoded = (value, options) => {
  const encoding = typeof options === "string" ? options : options && options.encoding;
  return encoding ? value.toString(encoding) : value;
};
export const readFile = (path, options) => fs("readFile", path).then(value => encoded(value, options));
export const writeFile = (path, data, options) => fs("writeFile", path, data, options);
export const appendFile = (path, data, options) => fs("appendFile", path, data, options);
export const mkdir = (path, options) => fs("mkdir", path, options);
export const readdir = (path, options) => fs("readdir", path, options);
export const rename = (from, to) => fs("rename", from, to);
export const unlink = path => fs("unlink", path);
export const copyFile = (from, to) => fs("copyFile", from, to);
export const readlink = path => fs("readlink", path);
export const realpath = path => fs("realpath", path);
export const access = (path, mode) => fs("access", path, mode);
export const rm = (path, options) => fs("rm", path, options);
export const rmdir = (path, options) => fs("rmdir", path, options);
export const stat = path => fs("stat", path);
export const lstat = path => fs("lstat", path);
export default { readFile, writeFile, appendFile, mkdir, readdir, rename, unlink,
  copyFile, readlink, realpath, access, rm, rmdir, stat, lstat };
"#;

const NODE_EVENTS_MODULE: &str = r#"
const events = globalThis.__pneEvents;
export const EventEmitter = events.EventEmitter;
export const once = events.once;
export const on = events.on;
export const getEventListeners = events.getEventListeners;
export const getMaxListeners = events.getMaxListeners;
export const setMaxListeners = events.setMaxListeners;
export const errorMonitor = events.errorMonitor;
export default EventEmitter;
"#;

const NODE_ASSERT_MODULE: &str = r#"
const api = globalThis.__pneAssert;
const assert = api.assert;
export const AssertionError = api.AssertionError;
export const fail = assert.fail;
export const ok = assert.ok;
export const equal = assert.equal;
export const notEqual = assert.notEqual;
export const strictEqual = assert.strictEqual;
export const notStrictEqual = assert.notStrictEqual;
export const deepEqual = assert.deepEqual;
export const notDeepEqual = assert.notDeepEqual;
export const deepStrictEqual = assert.deepStrictEqual;
export const notDeepStrictEqual = assert.notDeepStrictEqual;
export const throws = assert.throws;
export const doesNotThrow = assert.doesNotThrow;
export const ifError = assert.ifError;
export const rejects = assert.rejects;
export const doesNotReject = assert.doesNotReject;
export default assert;
"#;

const NODE_ASSERT_STRICT_MODULE: &str = r#"
import "node:assert";
const assert = globalThis.__pneAssert.strict;
export const AssertionError = globalThis.__pneAssert.AssertionError;
export const fail = assert.fail;
export const ok = assert.ok;
export const equal = assert.equal;
export const notEqual = assert.notEqual;
export const strictEqual = assert.strictEqual;
export const notStrictEqual = assert.notStrictEqual;
export const deepEqual = assert.deepEqual;
export const notDeepEqual = assert.notDeepEqual;
export const deepStrictEqual = assert.deepStrictEqual;
export const notDeepStrictEqual = assert.notDeepStrictEqual;
export const throws = assert.throws;
export const doesNotThrow = assert.doesNotThrow;
export const ifError = assert.ifError;
export const rejects = assert.rejects;
export const doesNotReject = assert.doesNotReject;
export default assert;
"#;

const NODE_UTIL_MODULE: &str = r#"
const util = globalThis.__pneUtil;
export const promisify = util.promisify;
export const callbackify = util.callbackify;
export const format = util.format;
export const formatWithOptions = util.formatWithOptions;
export const inspect = util.inspect;
export const inherits = util.inherits;
export const isDeepStrictEqual = util.isDeepStrictEqual;
export const stripVTControlCharacters = util.stripVTControlCharacters;
export const toUSVString = util.toUSVString;
export const types = util.types;
export default util;
"#;

const NODE_URL_MODULE: &str = r#"
const url = globalThis.__pneUrl;
export const parse = (input, base) => url("parse", input, base);
export const fileURLToPath = input => url("fileURLToPath", input);
export const pathToFileURL = input => url("pathToFileURL", input);
export default { parse, fileURLToPath, pathToFileURL };
"#;

const NODE_CRYPTO_MODULE: &str = r#"
const crypto = globalThis.__pneCryptoApi;
export const createHash = crypto.createHash;
export const createHmac = crypto.createHmac;
export const getHashes = crypto.getHashes;
export default crypto;
"#;

const NODE_BUFFER_MODULE: &str = r#"
const Buffer = globalThis.Buffer;
export { Buffer };
export const isBuffer = Buffer.isBuffer;
export const byteLength = Buffer.byteLength;
export const isEncoding = Buffer.isEncoding;
export const constants = { MAX_LENGTH: 16777216, MAX_STRING_LENGTH: 16777216 };
export default Buffer;
"#;

const NODE_TIMERS_MODULE: &str = r#"
const timers = globalThis.__pneTimersApi;
export const setTimeout = timers.setTimeout;
export const setInterval = timers.setInterval;
export const clearTimeout = timers.clearTimeout;
export const clearInterval = timers.clearInterval;
export default timers;
"#;

const NODE_TIMERS_PROMISES_MODULE: &str = r#"
const timers = globalThis.__pneTimersPromises;
export const setTimeout = timers.setTimeout;
export const setImmediate = timers.setImmediate;
export const setInterval = timers.setInterval;
export default timers;
"#;

fn read_transformed_source(path: &Path) -> Result<String, CliError> {
    let bytes = fs::read(path).map_err(CliError::Io)?;
    let source = std::str::from_utf8(&bytes).map_err(|_| CliError::ScriptSourceEncoding)?;
    if source_transform::should_transform(path) {
        let is_module = is_esm_module(path)?;
        source_transform::transform(path, source, is_module).map_err(|diagnostics| {
            CliError::SourceTransform {
                path: path.to_path_buf(),
                diagnostics,
            }
        })
    } else {
        Ok(source.to_owned())
    }
}

fn is_esm_module(path: &Path) -> Result<bool, CliError> {
    match path.extension().and_then(std::ffi::OsStr::to_str) {
        Some("mjs" | "mts" | "jsx" | "tsx") => Ok(true),
        Some("js" | "ts") => package_is_module(path),
        _ => Ok(false),
    }
}

fn package_is_module(path: &Path) -> Result<bool, CliError> {
    for directory in path.parent().into_iter().flat_map(Path::ancestors) {
        let manifest_path = directory.join("package.json");
        if manifest_path.is_file() {
            let manifest_text = fs::read_to_string(&manifest_path).map_err(CliError::Io)?;
            let manifest: serde_json::Value =
                serde_json::from_str(&manifest_text).map_err(CliError::PackageManifest)?;
            return Ok(manifest.get("type").and_then(serde_json::Value::as_str) == Some("module"));
        }
        if directory
            .file_name()
            .is_some_and(|name| name == "node_modules")
        {
            return Ok(false);
        }
    }
    Ok(false)
}

fn check_typescript(arguments: &[OsString]) -> Result<(), CliError> {
    if arguments.len() != 1 {
        return Err(CliError::Usage);
    }
    let path = PathBuf::from(&arguments[0]);
    let result = typecheck::check_file(&path).map_err(CliError::TypeCheck)?;
    if !result.diagnostics.is_empty() {
        std::io::stderr()
            .lock()
            .write_all(result.diagnostics.as_bytes())
            .map_err(CliError::Io)?;
    }
    if result.has_errors {
        return Err(CliError::TypeErrors);
    }
    Ok(())
}

fn start_javascript_runtime() -> Result<Runtime<Running<V8Engine>>, CliError> {
    let config = RuntimeBuilder::default()
        .build()
        .map_err(CliError::RuntimeConfig)?;
    let configured = Runtime::new()
        .configure(config)
        .map_err(CliError::RuntimeConfig)?;
    configured
        .start(V8Engine::default())
        .map_err(CliError::Runtime)
}

fn install_tarball(arguments: &[OsString]) -> Result<(), CliError> {
    if arguments.len() != 4 {
        return Err(CliError::Usage);
    }
    let integrity_text = arguments[1].to_str().ok_or(CliError::Usage)?;
    let expected_integrity =
        IntegrityHash::from_str(integrity_text).map_err(CliError::InvalidIntegrity)?;
    install_archive(
        PathBuf::from(&arguments[0]),
        expected_integrity,
        PathBuf::from(&arguments[2]),
        PathBuf::from(&arguments[3]),
    )
}

fn install_locked_tarball(arguments: &[OsString]) -> Result<(), CliError> {
    if arguments.len() != 4 {
        return Err(CliError::Usage);
    }
    let lockfile_path = PathBuf::from(&arguments[0]);
    let source = fs::read_to_string(&lockfile_path).map_err(CliError::Io)?;
    let graph = LockfileGraph::parse(&source).map_err(CliError::Lockfile)?;
    let package_key = arguments[1].to_str().ok_or(CliError::Usage)?;
    let integrity = graph
        .package_integrity(package_key)
        .cloned()
        .ok_or_else(|| CliError::MissingLockfileIntegrity(package_key.to_owned()))?;
    let tarball = package_archive_source(
        &graph,
        package_key,
        lockfile_path.parent().unwrap_or(Path::new(".")),
    )?;
    install_archive(
        PathBuf::from(tarball),
        integrity,
        PathBuf::from(&arguments[2]),
        PathBuf::from(&arguments[3]),
    )
}

fn install_locked_tree(arguments: &[OsString]) -> Result<(), CliError> {
    if arguments.len() != 4 {
        return Err(CliError::Usage);
    }
    let lockfile_path = PathBuf::from(&arguments[0]);
    let source = fs::read_to_string(&lockfile_path).map_err(CliError::Io)?;
    let graph = LockfileGraph::parse(&source).map_err(CliError::Lockfile)?;
    let importer = arguments[1].to_str().ok_or(CliError::Usage)?;
    let project_root = PathBuf::from(&arguments[2]);
    fs::create_dir_all(&project_root).map_err(CliError::Io)?;
    let project_root = fs::canonicalize(project_root).map_err(CliError::Io)?;
    let operating_system = node_compat::os::platform();
    let architecture = node_compat::os::architecture();
    let importer_paths =
        workspace_importer_paths(&graph, importer, operating_system, architecture)?;
    let importer_directory = resolve_importer_directory(&project_root, importer)?;
    let target = importer_directory.join("node_modules");
    if fs::symlink_metadata(&target).is_ok() {
        return Err(CliError::TargetExists(target));
    }
    let staging = tempfile::Builder::new()
        .prefix(".pne-install-")
        .tempdir_in(&project_root)
        .map_err(CliError::Io)?;
    let staged_modules = staging.path().join("node_modules");
    fs::create_dir(&staged_modules).map_err(CliError::Io)?;
    let virtual_store = VirtualStoreDir::new(&staged_modules).map_err(CliError::StorePath)?;
    let mut workspace_modules = BTreeMap::new();
    for workspace_importer in importer_paths
        .iter()
        .filter(|path| path.as_str() != importer)
    {
        let workspace_directory = resolve_importer_directory(&project_root, workspace_importer)?;
        let workspace_target = workspace_directory.join("node_modules");
        if fs::symlink_metadata(&workspace_target).is_ok() {
            return Err(CliError::TargetExists(workspace_target));
        }
        let workspace_staging = staging
            .path()
            .join("workspace-node-modules")
            .join(workspace_importer)
            .join("node_modules");
        fs::create_dir_all(&workspace_staging).map_err(CliError::Io)?;
        workspace_modules.insert(
            workspace_importer.clone(),
            (workspace_staging, workspace_target),
        );
    }
    let store_config = configured_store(PathBuf::from(&arguments[3]))?;
    let mut transaction = StoreTransaction::begin(store_config).map_err(CliError::Io)?;
    let mut order = Vec::new();
    let mut seen_packages = HashSet::new();
    for workspace_importer in &importer_paths {
        for package_key in graph
            .install_order_for_platform(workspace_importer, operating_system, architecture)
            .map_err(CliError::DependencyResolution)?
        {
            if seen_packages.insert(package_key.to_owned()) {
                order.push(package_key.to_owned());
            }
        }
    }
    let mut package_paths = HashMap::new();
    for package_key in &order {
        let integrity = graph
            .package_integrity(package_key)
            .cloned()
            .ok_or_else(|| CliError::MissingLockfileIntegrity((*package_key).to_owned()))?;
        let tarball = package_archive_source(&graph, package_key, &project_root)?;
        let name = package_name_from_key(package_key)?;
        let format = archive_format(&tarball)?;
        let archive = open_archive_source(&tarball)?;
        if integrity.algorithm() != cas::integrity::IntegrityAlgorithm::Sha512 {
            return Err(CliError::InvalidIntegrityAlgorithm);
        }
        let files = TarballStreamProcessor::new(format, Some(integrity))
            .ingest(archive, &mut transaction)
            .map_err(CliError::Archive)?;
        if files.is_empty() {
            return Err(CliError::EmptyPackage);
        }
        let package_dir = virtual_store
            .package_dir(package_key, &name)
            .map_err(CliError::VirtualStorePath)?;
        fs::create_dir_all(&package_dir).map_err(CliError::Io)?;
        link_package_files(&files, &transaction, &package_dir)?;
        package_paths.insert((*package_key).to_owned(), package_dir);
    }
    for package_key in &order {
        let package_dir = package_paths
            .get(package_key)
            .ok_or_else(|| CliError::MissingInstalledPackage((*package_key).to_string()))?;
        if let Some(dependencies) = graph.dependencies(package_key) {
            for identity in dependencies {
                let dependency_name = package_name_from_key(identity)?;
                let dependency_key = graph
                    .resolve_package_dependency(package_key, &dependency_name)
                    .ok_or_else(|| CliError::MissingInstalledPackage(identity.to_owned()))?;
                if optional_package_is_unsupported(
                    &graph,
                    dependency_key,
                    operating_system,
                    architecture,
                ) {
                    continue;
                }
                let dependency_dir = package_paths
                    .get(dependency_key)
                    .ok_or_else(|| CliError::MissingInstalledPackage(dependency_key.to_owned()))?;
                create_package_link(
                    dependency_dir,
                    &package_dir.join("node_modules").join(dependency_name),
                )?;
                link_package_binaries(
                    dependency_dir,
                    &package_dir.join("node_modules").join(".bin"),
                )?;
            }
        }
    }
    for workspace_importer in &importer_paths {
        let module_staging = if workspace_importer == importer {
            &staged_modules
        } else {
            workspace_modules
                .get(workspace_importer)
                .map(|(staging, _)| staging)
                .ok_or_else(|| CliError::MissingWorkspaceImporter(workspace_importer.clone()))?
        };
        if let Some(dependencies) = graph.importer_dependencies(workspace_importer) {
            for identity in dependencies {
                if let Some((dependency_name, relative)) = local_link_identity(identity) {
                    let source =
                        resolve_workspace_link(&project_root, workspace_importer, relative)?;
                    create_external_link(&source, &module_staging.join(&dependency_name))?;
                    link_package_binaries_at(&source, &source, &module_staging.join(".bin"), true)?;
                } else {
                    let dependency_name = package_name_from_key(identity)?;
                    let dependency_key = graph
                        .resolve_importer_dependency(workspace_importer, &dependency_name)
                        .ok_or_else(|| CliError::MissingInstalledPackage(identity.to_owned()))?;
                    if optional_package_is_unsupported(
                        &graph,
                        dependency_key,
                        operating_system,
                        architecture,
                    ) {
                        continue;
                    }
                    let dependency_dir = package_paths.get(dependency_key).ok_or_else(|| {
                        CliError::MissingInstalledPackage(dependency_key.to_owned())
                    })?;
                    if workspace_importer == importer {
                        create_package_link(
                            dependency_dir,
                            &module_staging.join(&dependency_name),
                        )?;
                        link_package_binaries(dependency_dir, &module_staging.join(".bin"))?;
                    } else {
                        create_external_link(
                            &final_package_path(dependency_dir, &staged_modules, &target)?,
                            &module_staging.join(&dependency_name),
                        )?;
                        link_package_binaries_at(
                            dependency_dir,
                            &final_package_path(dependency_dir, &staged_modules, &target)?,
                            &module_staging.join(".bin"),
                            true,
                        )?;
                    }
                }
            }
        }
    }
    for package_key in &order {
        let package_dir = package_paths
            .get(package_key)
            .ok_or_else(|| CliError::MissingInstalledPackage((*package_key).to_string()))?;
        let integrity = graph
            .package_integrity(package_key)
            .ok_or_else(|| CliError::MissingLockfileIntegrity(package_key.clone()))?;
        let tarball = package_archive_source(&graph, package_key, &project_root)?;
        let mut lifecycle = LifecycleExecutor::new(package_dir)
            .environment_variable("npm_package_resolved", tarball)
            .environment_variable("npm_package_integrity", integrity.to_string());
        if graph.package_is_optional(package_key) == Some(true) {
            lifecycle = lifecycle.environment_variable("npm_package_optional", "true");
        }
        lifecycle
            .run_manifest(&package_dir.join("package.json"))
            .map_err(CliError::Lifecycle)?;
    }
    transaction
        .commit_with(|| {
            fs::rename(&staged_modules, &target)?;
            let mut published = vec![target.clone()];
            for (workspace_staging, workspace_target) in workspace_modules.values() {
                if let Err(error) = fs::rename(workspace_staging, workspace_target) {
                    for published_target in published.iter().rev() {
                        let _ = fs::remove_dir_all(published_target);
                    }
                    return Err(error);
                }
                published.push(workspace_target.clone());
            }
            let mut lifecycle_importers = importer_paths.clone();
            lifecycle_importers.sort_by_key(|path| path == importer);
            for workspace_importer in lifecycle_importers {
                let workspace_directory = project_root.join(&workspace_importer);
                let manifest = workspace_directory.join("package.json");
                if manifest.is_file()
                    && let Err(error) =
                        LifecycleExecutor::new(&workspace_directory).run_manifest(&manifest)
                {
                    for published_target in published.iter().rev() {
                        let _ = fs::remove_dir_all(published_target);
                    }
                    return Err(std::io::Error::other(error.to_string()));
                }
            }
            drop(staging);
            Ok(())
        })
        .map_err(CliError::Io)?;
    println!(
        "Installed {} packages from importer {importer}",
        package_paths.len()
    );
    Ok(())
}

fn final_package_path(
    package: &Path,
    staged_root: &Path,
    final_root: &Path,
) -> Result<PathBuf, CliError> {
    let relative = package
        .strip_prefix(staged_root)
        .map_err(|_| CliError::UnsafeArchivePath)?;
    Ok(final_root.join(relative))
}

fn create_package_link(source: &Path, destination: &Path) -> Result<(), CliError> {
    let parent = destination.parent().ok_or(CliError::UnsafePackageName(
        destination.display().to_string(),
    ))?;
    fs::create_dir_all(parent).map_err(CliError::Io)?;
    let target = relative_path(source, parent)?;
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, destination).map_err(CliError::Io)
    }
    #[cfg(windows)]
    if source.is_dir() {
        std::os::windows::fs::symlink_dir(target, destination).map_err(CliError::Io)
    } else {
        std::os::windows::fs::symlink_file(target, destination).map_err(CliError::Io)
    }
}

fn create_external_link(source: &Path, destination: &Path) -> Result<(), CliError> {
    let parent = destination.parent().ok_or(CliError::UnsafePackageName(
        destination.display().to_string(),
    ))?;
    fs::create_dir_all(parent).map_err(CliError::Io)?;
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(source, destination).map_err(CliError::Io)
    }
    #[cfg(windows)]
    if source.is_dir() {
        std::os::windows::fs::symlink_dir(source, destination).map_err(CliError::Io)
    } else {
        std::os::windows::fs::symlink_file(source, destination).map_err(CliError::Io)
    }
}

fn link_package_binaries(package: &Path, bin_directory: &Path) -> Result<(), CliError> {
    link_package_binaries_at(package, package, bin_directory, false)
}

fn link_package_binaries_at(
    package: &Path,
    final_package: &Path,
    bin_directory: &Path,
    stable_target: bool,
) -> Result<(), CliError> {
    let manifest_path = package.join("package.json");
    let manifest_text = fs::read_to_string(&manifest_path).map_err(CliError::Io)?;
    let manifest: serde_json::Value =
        serde_json::from_str(&manifest_text).map_err(CliError::PackageManifest)?;
    let Some(bin) = manifest.get("bin") else {
        return Ok(());
    };
    let entries = if let Some(target) = bin.as_str() {
        let package_name = manifest
            .get("name")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| {
                CliError::InvalidPackageManifest(
                    "a string bin field requires a package name".to_owned(),
                )
            })?;
        let command = package_name.rsplit('/').next().unwrap_or(package_name);
        vec![(command.to_owned(), target.to_owned())]
    } else if let Some(entries) = bin.as_object() {
        entries
            .iter()
            .map(|(command, target)| {
                target
                    .as_str()
                    .map(|target| (command.clone(), target.to_owned()))
                    .ok_or_else(|| {
                        CliError::InvalidPackageManifest(format!(
                            "bin target for {command} must be a string"
                        ))
                    })
            })
            .collect::<Result<Vec<_>, _>>()?
    } else {
        return Err(CliError::InvalidPackageManifest(
            "bin must be a string or object".to_owned(),
        ));
    };
    for (command, target) in entries {
        if command.is_empty() || command.contains(['/', '\\']) || command == "." || command == ".."
        {
            return Err(CliError::UnsafeBinName(command));
        }
        let target_path = Path::new(&target);
        if target_path.is_absolute()
            || target_path.components().any(|component| {
                matches!(
                    component,
                    std::path::Component::ParentDir
                        | std::path::Component::RootDir
                        | std::path::Component::Prefix(_)
                )
            })
        {
            return Err(CliError::UnsafeBinTarget(target));
        }
        let executable = package.join(target_path);
        if !executable.is_file() {
            return Err(CliError::MissingPackageBinary(executable));
        }
        fs::create_dir_all(bin_directory).map_err(CliError::Io)?;
        let destination = bin_directory.join(command);
        match fs::symlink_metadata(&destination) {
            Ok(_) => continue,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let final_executable = final_package.join(target_path);
                if stable_target {
                    create_external_link(&final_executable, &destination)?;
                } else {
                    create_package_link(&executable, &destination)?;
                }
            }
            Err(error) => return Err(CliError::Io(error)),
        }
    }
    Ok(())
}

fn relative_path(target: &Path, base: &Path) -> Result<PathBuf, CliError> {
    let target_components = target.components().collect::<Vec<_>>();
    let base_components = base.components().collect::<Vec<_>>();
    let shared = target_components
        .iter()
        .zip(&base_components)
        .take_while(|(left, right)| left == right)
        .count();
    if shared == 0 {
        return Err(CliError::CannotCreateRelativeLink);
    }
    let mut relative = PathBuf::new();
    for component in &base_components[shared..] {
        if matches!(component, std::path::Component::Normal(_)) {
            relative.push("..");
        }
    }
    for component in &target_components[shared..] {
        relative.push(component.as_os_str());
    }
    Ok(relative)
}

fn package_name_from_key(package_key: &str) -> Result<String, CliError> {
    let (name, _) = package_identity_from_key(package_key)?;
    PackageName::parse(&name)
        .map(|package_name| package_name.as_str().to_owned())
        .map_err(|_| CliError::UnsafePackageName(package_key.to_owned()))
}

fn package_archive_source(
    graph: &LockfileGraph,
    package_key: &str,
    config_directory: &Path,
) -> Result<String, CliError> {
    if let Some(source) = graph.package_tarball(package_key) {
        return Ok(source.to_owned());
    }
    let (package_name, version) = package_identity_from_key(package_key)?;
    let mut registry = configured_registry(&package_name, config_directory)?;
    let unscoped_name = package_name.rsplit('/').next().unwrap_or(&package_name);
    let filename = format!("{unscoped_name}-{version}.tgz");
    registry
        .path_segments_mut()
        .map_err(|()| CliError::RegistryUrlCannotBeBase)?
        .pop_if_empty()
        .push(&package_name)
        .push("-")
        .push(&filename);
    Ok(registry.to_string())
}

fn package_identity_from_key(package_key: &str) -> Result<(String, String), CliError> {
    let package_key = package_key.strip_prefix('/').unwrap_or(package_key);
    let package_key = package_key.split('(').next().unwrap_or(package_key);
    let separator = if package_key.starts_with('@') {
        package_key.rfind('@')
    } else {
        package_key.find('@')
    }
    .ok_or_else(|| CliError::InvalidPackageKey(package_key.to_owned()))?;
    let name = &package_key[..separator];
    let version = &package_key[separator + 1..];
    if name.is_empty() || version.is_empty() {
        return Err(CliError::InvalidPackageKey(package_key.to_owned()));
    }
    PackageName::parse(name).map_err(|_| CliError::UnsafePackageName(package_key.to_owned()))?;
    Ok((name.to_owned(), version.to_owned()))
}

fn configured_registry(package_name: &str, config_directory: &Path) -> Result<url::Url, CliError> {
    if let Some(registry) =
        std::env::var_os("npm_config_registry").or_else(|| std::env::var_os("NPM_CONFIG_REGISTRY"))
    {
        let registry = registry.to_string_lossy();
        return registry_url(&registry);
    }
    let npmrc = config_directory.join(".npmrc");
    let configuration = match fs::read_to_string(npmrc) {
        Ok(configuration) => configuration,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(CliError::Io(error)),
    };
    let scoped_key = package_name
        .strip_prefix('@')
        .and_then(|name| name.split_once('/'))
        .map(|(scope, _)| format!("@{scope}:registry"));
    let mut default_registry = None;
    let mut scoped_registry = None;
    for line in configuration.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        if key == "registry" {
            default_registry = Some(value);
        } else if scoped_key.as_deref() == Some(key) {
            scoped_registry = Some(value);
        }
    }
    let registry = scoped_registry
        .or(default_registry)
        .unwrap_or("https://registry.npmjs.org/");
    registry_url(registry)
}

fn registry_url(source: &str) -> Result<url::Url, CliError> {
    let mut registry = url::Url::parse(source).map_err(CliError::RegistryUrlParse)?;
    if !registry.path().ends_with('/') {
        let path = format!("{}/", registry.path());
        registry.set_path(&path);
    }
    Ok(registry)
}

fn local_link_identity(identity: &str) -> Option<(String, &str)> {
    let separator = identity
        .rfind("@link:")
        .map(|index| (index, "@link:".len()))?;
    let (index, marker_length) = separator;
    Some((
        identity[..index].to_owned(),
        &identity[index + marker_length..],
    ))
}

fn workspace_importer_paths(
    graph: &LockfileGraph,
    root: &str,
    operating_system: &str,
    architecture: &str,
) -> Result<Vec<String>, CliError> {
    graph
        .install_order_for_platform(root, operating_system, architecture)
        .map_err(CliError::DependencyResolution)?;
    Ok(graph.importer_keys().map(str::to_owned).collect())
}

fn optional_package_is_unsupported(
    graph: &LockfileGraph,
    package_key: &str,
    operating_system: &str,
    architecture: &str,
) -> bool {
    graph.package_is_optional(package_key) == Some(true)
        && graph.package_supports_platform(package_key, operating_system, architecture)
            == Some(false)
}

fn resolve_workspace_link(
    project_root: &Path,
    importer: &str,
    relative: &str,
) -> Result<PathBuf, CliError> {
    let relative_path = Path::new(relative);
    if relative_path.is_absolute() {
        return Err(CliError::UnsafeWorkspaceLink(relative.to_owned()));
    }
    let project_root = fs::canonicalize(project_root).map_err(CliError::Io)?;
    let importer_root = resolve_importer_directory(&project_root, importer)?;
    let target = fs::canonicalize(importer_root.join(relative_path)).map_err(CliError::Io)?;
    if !target.starts_with(&project_root) || !target.is_dir() {
        return Err(CliError::UnsafeWorkspaceLink(relative.to_owned()));
    }
    Ok(target)
}

fn resolve_importer_directory(project_root: &Path, importer: &str) -> Result<PathBuf, CliError> {
    let importer_path = Path::new(importer);
    if importer_path.is_absolute()
        || importer_path.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return Err(CliError::UnsafeWorkspaceLink(importer.to_owned()));
    }
    let project_root = fs::canonicalize(project_root).map_err(CliError::Io)?;
    let importer_directory =
        fs::canonicalize(project_root.join(importer_path)).map_err(CliError::Io)?;
    if !importer_directory.starts_with(&project_root) || !importer_directory.is_dir() {
        return Err(CliError::UnsafeWorkspaceLink(importer.to_owned()));
    }
    Ok(importer_directory)
}

fn configured_store(root: PathBuf) -> Result<StoreConfig, CliError> {
    let width =
        std::env::var("PNE_CAS_SHARD_WIDTH").map_err(|_| CliError::MissingStoreShardWidth)?;
    let width = width
        .parse::<usize>()
        .map_err(|_| CliError::InvalidStoreShardWidth(width))?;
    StoreConfig::builder(root)
        .shard_width(width)
        .build()
        .map_err(CliError::Store)
}

fn install_archive(
    archive_path: PathBuf,
    expected_integrity: IntegrityHash,
    store_root: PathBuf,
    package_root: PathBuf,
) -> Result<(), CliError> {
    let source = archive_path.to_str().ok_or(CliError::Usage)?.to_owned();
    if expected_integrity.algorithm() != cas::integrity::IntegrityAlgorithm::Sha512 {
        return Err(CliError::InvalidIntegrityAlgorithm);
    }
    if fs::symlink_metadata(&package_root).is_ok() {
        return Err(CliError::TargetExists(package_root));
    }
    let format = if source == "-" {
        TarballFormat::Gzip
    } else {
        archive_format(&source)?
    };
    let store_config = configured_store(store_root)?;
    let mut transaction = StoreTransaction::begin(store_config.clone()).map_err(CliError::Io)?;
    let integrity_text = expected_integrity.to_string();
    let archive = open_archive_source(&source)?;
    let processor = TarballStreamProcessor::new(format, Some(expected_integrity));
    let files = processor
        .ingest(archive, &mut transaction)
        .map_err(CliError::Archive)?;
    if files.is_empty() {
        transaction.abort();
        return Err(CliError::EmptyPackage);
    }
    let package_staging = stage_package_files(
        &files,
        &transaction,
        &package_root,
        &source,
        &integrity_text,
    )?;
    transaction
        .commit_with(|| publish_package(package_staging, &package_root))
        .map_err(CliError::Io)?;
    println!("Installed {} package files", files.len());
    Ok(())
}

fn archive_format(source: &str) -> Result<TarballFormat, CliError> {
    let archive_name = if source.starts_with("http://")
        || source.starts_with("https://")
        || source.starts_with("file:")
    {
        node_compat::url::parse(source, None)
            .map_err(CliError::ArchiveUrlParse)?
            .path()
            .to_owned()
    } else {
        source.split(['?', '#']).next().unwrap_or(source).to_owned()
    };
    TarballFormat::from_extension(&archive_name).ok_or(CliError::UnsupportedArchive(archive_name))
}

fn open_archive_source(source: &str) -> Result<Box<dyn Read>, CliError> {
    if source == "-" {
        return Ok(Box::new(std::io::stdin()));
    }
    if source.starts_with("http://") || source.starts_with("https://") {
        return Ok(Box::new(
            node_compat::fetcher::open(source).map_err(CliError::Fetch)?,
        ));
    }
    let path = if source.starts_with("file:") {
        let parsed = node_compat::url::parse(source, None).map_err(CliError::ArchiveUrlParse)?;
        node_compat::url::file_url_to_path(&parsed).map_err(CliError::ArchiveUrl)?
    } else {
        PathBuf::from(source)
    };
    Ok(Box::new(fs::File::open(path).map_err(CliError::Io)?))
}

fn stage_package_files(
    files: &[tarball::ExtractedFile],
    transaction: &StoreTransaction,
    target: &Path,
    resolved: &str,
    integrity: &str,
) -> Result<tempfile::TempDir, CliError> {
    let parent = target
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(CliError::Io)?;
    let staging = tempfile::Builder::new()
        .prefix(".pne-install-")
        .tempdir_in(parent)
        .map_err(CliError::Io)?;
    link_package_files(files, transaction, staging.path())?;
    LifecycleExecutor::new(staging.path())
        .environment_variable("npm_package_resolved", resolved)
        .environment_variable("npm_package_integrity", integrity)
        .run_manifest(&staging.path().join("package.json"))
        .map_err(CliError::Lifecycle)?;
    Ok(staging)
}

fn link_package_files(
    files: &[tarball::ExtractedFile],
    transaction: &StoreTransaction,
    package_root: &Path,
) -> Result<(), CliError> {
    for file in files {
        let relative = match file.path.strip_prefix("package/") {
            Some(package_relative) => package_relative,
            None => file.path.as_str(),
        };
        let destination = package_root.join(relative);
        let destination_parent = destination.parent().ok_or(CliError::UnsafeArchivePath)?;
        fs::create_dir_all(destination_parent).map_err(CliError::Io)?;
        let source = transaction
            .staged_path(file.address)
            .ok_or(CliError::MissingStagedBlob(file.address))?;
        if file.mode == 0o444 {
            link_with_fallback(
                source,
                &destination,
                &[&ReflinkStrategy, &HardlinkStrategy, &CopyFallbackStrategy],
            )
            .map_err(CliError::Io)?;
        } else {
            link_with_fallback(
                source,
                &destination,
                &[&ReflinkStrategy, &CopyFallbackStrategy],
            )
            .map_err(CliError::Io)?;
            set_file_mode(&destination, file.mode).map_err(CliError::Io)?;
        }
    }
    Ok(())
}

fn publish_package(staging: tempfile::TempDir, target: &Path) -> std::io::Result<()> {
    let staging_path = staging.keep();
    if let Err(error) = fs::rename(&staging_path, target) {
        let _ = fs::remove_dir_all(&staging_path);
        return Err(error);
    }
    Ok(())
}

fn set_file_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode & 0o777))
    }
    #[cfg(not(unix))]
    {
        let mut permissions = fs::metadata(path)?.permissions();
        permissions.set_readonly(mode & 0o222 == 0);
        fs::set_permissions(path, permissions)
    }
}

#[derive(Debug, Error)]
enum CliError {
    #[error("invalid command arguments\n{USAGE}")]
    Usage,
    #[error("invalid integrity string: {0}")]
    InvalidIntegrity(#[source] IntegrityHashError),
    #[error("install-tarball currently accepts SHA-512 SRI values")]
    InvalidIntegrityAlgorithm,
    #[error("unsupported archive extension: {0}")]
    UnsupportedArchive(String),
    #[error("package destination already exists: {}", .0.display())]
    TargetExists(PathBuf),
    #[error("invalid store configuration: {0}")]
    Store(#[source] StoreConfigError),
    #[error("PNE_CAS_SHARD_WIDTH must be set to configure the CAS layout")]
    MissingStoreShardWidth,
    #[error("PNE_CAS_SHARD_WIDTH is not a valid integer: {0}")]
    InvalidStoreShardWidth(String),
    #[error("invalid store path: {0}")]
    StorePath(#[source] StorePathError),
    #[error("invalid virtual store path: {0}")]
    VirtualStorePath(#[source] VirtualStorePathError),
    #[error("archive ingestion failed: {0}")]
    Archive(#[source] TarballError),
    #[error("archive download failed: {0}")]
    Fetch(#[source] FetchError),
    #[error("invalid package archive URL: {0}")]
    ArchiveUrl(#[source] UrlConversionError),
    #[error("could not parse package archive URL: {0}")]
    ArchiveUrlParse(#[source] url::ParseError),
    #[error("could not parse configured package registry URL: {0}")]
    RegistryUrlParse(#[source] url::ParseError),
    #[error("configured package registry URL cannot contain path segments")]
    RegistryUrlCannotBeBase,
    #[error("lockfile could not be parsed: {0}")]
    Lockfile(#[source] LockfileError),
    #[error("lockfile dependency graph is incomplete: {0}")]
    DependencyResolution(#[source] DependencyResolutionError),
    #[error("package {0} has no integrity entry in the lockfile")]
    MissingLockfileIntegrity(String),
    #[error("lockfile package key has no valid name and version: {0}")]
    InvalidPackageKey(String),
    #[error("package key cannot be mapped safely to a package directory: {0}")]
    UnsafePackageName(String),
    #[error("lockfile package {0} was not materialized in the virtual store")]
    MissingInstalledPackage(String),
    #[error("workspace importer {0} has no staged node_modules tree")]
    MissingWorkspaceImporter(String),
    #[error("package manifest is not valid JSON: {0}")]
    PackageManifest(#[source] serde_json::Error),
    #[error("package manifest is invalid for bin linking: {0}")]
    InvalidPackageManifest(String),
    #[error("package bin command name is invalid: {0}")]
    UnsafeBinName(String),
    #[error("package bin target escapes its package: {0}")]
    UnsafeBinTarget(String),
    #[error("package bin target does not exist: {}", .0.display())]
    MissingPackageBinary(PathBuf),
    #[error("workspace dependency path escapes the project or does not name a directory: {0}")]
    UnsafeWorkspaceLink(String),
    #[error("package link paths do not share a filesystem root")]
    CannotCreateRelativeLink,
    #[error("archive contains a path that cannot be installed")]
    UnsafeArchivePath,
    #[error("content-addressed blob {0} was not staged")]
    MissingStagedBlob(cas::address::ContentAddress),
    #[error("archive contains no regular package files")]
    EmptyPackage,
    #[error("package lifecycle hook failed: {0}")]
    Lifecycle(#[source] LifecycleError),
    #[error("filesystem operation failed: {0}")]
    Io(#[source] std::io::Error),
    #[error("runtime configuration failed: {0}")]
    RuntimeConfig(#[source] RuntimeConfigError),
    #[error("JavaScript runtime failed: {0}")]
    Runtime(#[source] RuntimeError),
    #[error("could not transform source file {}:\n{diagnostics}", .path.display())]
    SourceTransform { path: PathBuf, diagnostics: String },
    #[error("TypeScript type checker failed: {0}")]
    TypeCheck(String),
    #[error("TypeScript type checking found errors")]
    TypeErrors,
    #[error("script source must be UTF-8")]
    ScriptSourceEncoding,
    #[error("self-contained application failed: {0}")]
    Sea(String),
}
