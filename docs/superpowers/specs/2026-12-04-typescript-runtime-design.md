# TypeScript runtime design

## Intent

Allow `pne <file>` to execute TypeScript files by removing TypeScript-only
syntax before passing the generated JavaScript to the existing V8 runtime.

## Goals

- Transform `.ts`, `.mts`, and `.cts` files before V8 execution.
- Preserve the current JavaScript path and `pne eval <source>` behavior.
- Report parser and transformer diagnostics with the source filename.
- Keep transformation in the CLI and the native V8 boundary in `v8-engine`.
- Use Oxc's Rust transformer and code generator.

## Out of scope

This sprint does not type-check, resolve or execute imports, transform JSX/TSX,
emit source maps, or add Node APIs. Type-only syntax is erased; runtime TypeScript
constructs are handled according to Oxc's TypeScript transform.

## Approaches

1. Use Oxc's Rust parser, semantic analysis, TypeScript transformer, and code
   generator. This fits the Rust workspace and keeps transformation native.
2. Invoke the TypeScript compiler as a subprocess. This adds a runtime tool
   requirement and makes execution depend on an external installation.
3. Strip type syntax with local text processing. This cannot safely distinguish
   TypeScript syntax from JavaScript expressions and is not suitable for runtime
   execution.

Use Oxc's Rust APIs. Its official documentation exposes a TypeScript transform
pipeline and a synchronous Rust API, while the other approaches either add an
external runtime dependency or cannot parse the language safely.

## Constraints and behavior

- File extension selects TypeScript transformation; JavaScript files are passed
  through unchanged.
- `eval` remains JavaScript-only because it has no filename from which to infer
  TypeScript syntax.
- TypeScript diagnostics fail execution before V8 starts running the generated
  program.
- Type checking is not performed. Successful transformation does not assert
  that TypeScript types are valid.
- `.tsx` is not accepted as a supported TypeScript input in this sprint because
  JSX lowering needs a runtime policy that the CLI does not yet expose.

## Verification

The implementation should be checked with TypeScript syntax erasure, unchanged
JavaScript execution, and clear diagnostics for malformed TypeScript.
