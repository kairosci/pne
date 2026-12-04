# ESM module loading Implementation Plan

**Goal:** Execute static ESM imports from module-mode files and installed packages.

**Architecture:** Add a module-source loader contract in `core`, expose module
execution through `Runtime` and `EngineBackend`, and implement V8's module
resolver callback with per-execution canonical-path and script-id caches. The
CLI supplies a loader backed by `NodeModuleResolver` and Oxc source transforms.

**Tech Stack:** Rust, V8 158.0.0, existing `engine_core::module_graph`, Oxc
0.155.0.

**Spec:** `docs/superpowers/specs/2026-12-04-esm-module-loading-design.md`

## Global Constraints

- Keep package resolution and runtime policy in Rust.
- Preserve `pne eval` script evaluation.
- Keep module cache handles alive through instantiate and evaluate.
- Reject unsupported module formats and built-ins with explicit errors.

## Review Focus

- Cycles: one V8 module identity per canonical file path.
- Duplicate package imports: resolve to one module instance.
- Package `exports`: use import conditions and refuse blocked subpaths.
- Source transforms: TSX and automatic JSX imports compile as modules.
- Loader errors: surface the requested specifier and referrer path.

## Tasks

### Task 1: Define the loader contract

**Files:** `crates/core/src/module_graph.rs`, `crates/core/src/runtime.rs`

- [x] Define an owned loaded-module record containing canonical path and UTF-8
  source.
- [x] Define a loader trait that resolves and reads a specifier relative to a
  referrer.
- [x] Add a module execution method to `EngineBackend` and `Runtime` without
  changing the existing script `execute` method.

### Task 2: Execute a V8 module graph

**Files:** `crates/v8-engine/src/engine.rs`

- [x] Compile source with a module `ScriptOrigin` naming the canonical path.
- [x] Resolve requests through the loader callback and cache modules by path
  and V8 script id.
- [x] Instantiate and evaluate the root graph, preserving exception messages.
- [x] Keep callback state and global module handles alive for the full operation.

### Task 3: Connect file execution

**Files:** `crates/cli/src/main.rs`, `crates/cli/src/source_transform.rs`

- [x] Implement a CLI loader using `NodeModuleResolver::new(Import)`.
- [x] Read UTF-8 modules, transform supported source extensions, and return
  canonical module identifiers.
- [x] Route ESM-mode files through module execution while preserving classic
  script execution for CommonJS-mode files and `pne eval`.
- [x] Update README and roadmap to list CommonJS, built-ins, and async modules
  as remaining work.

### Task 4: Verify

- [x] Verify relative imports, package exports, cycles, JSX runtime imports,
  syntax errors, and missing-module diagnostics through the CLI.
- [x] Run formatting, workspace checks, and Clippy.
- [x] Run CLI integration tests, including the ESM scenarios above.
