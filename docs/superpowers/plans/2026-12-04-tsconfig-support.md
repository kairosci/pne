# TypeScript project configuration support Implementation Plan

**Goal:** Make `pne check <file>` use the nearest TypeScript project config.

**Architecture:** Discover the nearest config from the canonical input path,
parse it using `tsr_tsoptions` and `CompilerConfigHost`, then pass the resulting
`ParsedCommandLine` and shared filesystem to the existing checker session.
Without a config, preserve the current single-file path.

**Tech Stack:** Rust, `tsr_tsoptions` 0.4.0, `tsr_compiler` 0.4.0, `tsr_vfs`.

**Spec:** `docs/superpowers/specs/2026-12-04-tsconfig-support-design.md`

## Global Constraints

- Keep `tsr` dependencies pinned at 0.4.0.
- Keep `pne <file.ts>` transpile-and-run behavior unchanged.
- Use a live config host; the CLI's OS filesystem has no immutable snapshot.
- Do not emit JavaScript from `pne check`.

## Review Focus

- No config exists: preserve the existing one-file semantics.
- Config extends another file: resolve relative paths from the right config.
- Include/exclude patterns: use the configured root file set.
- Invalid config syntax/options: show config diagnostics and return failure.
- TSX without an explicit JSX option: keep the current preserve default.

## Tasks

### Task 1: Load project config

**Files:** `crates/cli/src/typecheck.rs`

- [x] Discover the nearest `tsconfig.json` from the canonical source directory.
- [x] Build `CompilerConfigHost::new_live` over the shared `BundledFs` host.
- [x] Parse the config using `get_parsed_command_line_of_config_file`.
- [x] Use the parsed project roots and compiler options; preserve the current
  single-file fallback when no config exists.
- [x] Add config parsing diagnostics to the program diagnostic list.

### Task 2: Update CLI documentation

**Files:** `README.md`, `crates/cli/src/main.rs`

- [x] Explain nearest-config discovery and project-file selection.
- [x] Remove `tsconfig.json` support from the incomplete roadmap, retaining
  broader checker compatibility and project-reference limits.

### Task 3: Verify the change

- [x] Run `cargo fmt --all -- --check`.
- [x] Run `cargo check -p cli` and `cargo clippy -p cli --all-targets -- -D warnings`.
- [ ] Check the full CLI regression suite when test execution is authorized.
