# JSON Module Cache Implementation Plan

> **For agentic workers:** Follow the current session's standing constraints and implement this plan task by task.

**Goal:** Share one mutable JSON object between ESM import and CommonJS `require()` for the same canonical JSON file in a V8 runtime context.

**Architecture:** Keep JSON decoding and validation in the CLI loader. Generate ESM and CommonJS module source that accesses one runtime-context cache keyed by canonical path. Both execution paths then receive the exact same JavaScript object.

**Tech Stack:** Rust, V8, `serde_json`, existing `FileModuleLoader` JSON source generation.

**Spec:** `docs/superpowers/specs/2026-12-04-json-module-cache-design.md`

## Global Constraints

- ESM JSON imports continue to require exactly `with { type: "json" }`.
- ESM JSON modules expose only a default export.
- CommonJS JSON modules continue to assign the decoded value to `module.exports`.
- Do not add or run tests unless the user asks.
- No Git repository metadata is present in the workspace.

## Review Focus

- Different spellings or symlinks for one file must converge through canonical path identity.
- JSON object mutation in either module system must be visible to the other.
- Invalid JSON must still fail before module source executes.
- Distinct runtime contexts must not share mutable JSON objects.
- ESM import attributes and default-only exports must retain their current behavior.

---

### Task 1: Shared runtime-context JSON cache

**Files:**
- Modify `crates/cli/src/main.rs`: generate JSON module source keyed by canonical path.
- Modify `crates/v8-engine/src/engine.rs`: initialize the internal context cache before module execution.
- Modify `README.md`: document ESM/CommonJS JSON cache identity.

**Interfaces:**
- Keep `json_module_source(path: &Path, esm: bool) -> Result<String, String>`.
- Generated source uses one internal `globalThis` cache with a null prototype and canonical path keys.
- ESM cache misses parse once and export `default`; CommonJS cache misses parse once and set `module.exports`.

- [x] Update `json_module_source` to emit cache lookup/initialization code for both formats.
- [x] Initialize the cache once per V8 context using a null-prototype object.
- [x] Document that ESM import and CommonJS require share one object by canonical path.
- [x] Run `cargo fmt --all -- --check` (formatting was applied with `cargo fmt --all`, which completed successfully).
- [x] Run `cargo check --workspace`.
- [x] Run `cargo clippy --workspace --all-targets -- -D warnings`.
- [x] Run `cargo doc --workspace --no-deps`.
