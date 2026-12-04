# SEA Bundling Implementation Plan

**Goal:** Build self-extracting PNE executables whose embedded application runs
without the original source tree.

**Architecture:** Add a `sea` crate with three modules matching the capability
map. `format` owns the versioned trailer, JSON manifest, checksum, bounds checks,
and path validation. `builder` collects the application tree and appends the
encoded payload to a copy of the running executable. `bootstrap` detects the
trailer at startup, extracts files into a private temporary directory, and
returns the entry path. The `cli` crate exposes `pne sea build <entry> <output>`
and routes embedded executables through the existing file loader.

**Spec:** `docs/superpowers/specs/2026-12-04-sea-bundling-capability-map.md`

## Global Constraints

- Keep resolution, transforms, and runtime policy in Rust.
- Reuse the existing ESM/CommonJS loader from extracted files.
- Validate checksum, lengths, offsets, and paths before extraction.
- Produce a host-platform executable in V1; cross-target output remains later work.
- Do not embed symbolic links or computed module specifiers in V1.

## Tasks

### Task 1: Define the payload envelope (`sea-format`)

- [x] Add the `sea` workspace crate.
- [x] Encode a JSON manifest, concatenated contents, and a fixed trailer with
  magic, version, manifest length, data length, and a BLAKE3 checksum.
- [x] Reject truncated lengths, unsupported versions, checksum mismatches,
  duplicate paths, unsafe paths, and offsets outside the data.
- [x] Parse only the trailer and payload region instead of reading the whole executable.
- [x] Cover round-trip, corruption, truncation, version, and path-validation cases.

### Task 2: Collect and append the application (`sea-builder`, `sea-cli`)

- [x] Resolve the application root from the nearest `package.json`.
- [x] Collect the application tree deterministically, skipping `.git`, `target`,
  `.pne`, symbolic links, and the selected output file.
- [x] Cap payload size and reject non-UTF-8 or unsafe paths.
- [x] Copy the running executable and append the encoded payload.
- [x] Expose `pne sea build <entry> <output>` and document it in the CLI usage.

### Task 3: Run an embedded application (`sea-bootstrap`)

- [x] Detect an embedded trailer in the running executable at startup.
- [x] Extract files into a fresh private temporary directory.
- [x] Preserve executable permissions for embedded files.
- [x] Run the declared entry through the existing ESM/CommonJS loader.
- [x] Keep invocation arguments in `process.argv` and never inject the extraction path.
- [x] Remove the extraction directory when execution ends.

### Task 4: Verify and document

- [x] Run `cargo test -p sea --test payload`.
- [x] Run `cargo test -p cli --test e2e_sea`.
- [x] Run `cargo fmt --all -- --check`.
- [x] Run `cargo clippy -p sea -p cli --all-targets --offline -- -D warnings`.
- [x] Update README with the SEA behavior and remaining boundaries.
