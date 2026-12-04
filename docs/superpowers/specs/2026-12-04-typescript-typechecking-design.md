# TypeScript type checking design

## Intent

Provide an explicit CLI command that checks TypeScript source without changing
the existing runtime's transpile-and-execute behavior.

## Goals

- Add `pne check <file.ts>` for `.ts`, `.tsx`, `.mts`, and `.cts` source files.
- Run a Rust-embedded TypeScript checker with bundled standard library types.
- Resolve source files and declarations from the filesystem around the input,
  including installed `node_modules` declarations.
- Display source locations and TypeScript diagnostic codes.
- Exit unsuccessfully when any diagnostic is an error.

## Out of scope

This sprint does not read `tsconfig.json`, check JavaScript, emit JavaScript,
or type-check implicitly during `pne <file>` execution. Project references and
the full TypeScript compiler compatibility surface remain future work.

## Approaches

1. Embed `tsr` through its Rust session API. This avoids an external process and
   can use a filesystem host plus bundled standard library declarations.
2. Invoke the `tsrust` executable. This requires a separate compiler binary to
   be installed alongside PNE.
3. Use Oxc semantic analysis. Oxc's parser and transformer do not provide
   TypeScript type checking.

Use the embedded `tsr` API, pinned to version 0.4.0. The API is explicitly
unstable and targets TypeScript 7.1 beta, so the command reports the supported
scope plainly and remains separate from JavaScript execution.

The CLI uses `Program::load_live` because the OS filesystem adapter has no
immutable snapshot identifier. The command performs one synchronous load and
check operation using fresh resolver state.

## Constraints and behavior

- The command checks one TypeScript source root and follows imports through the
  host filesystem.
- This initial slice uses the compiler's default options; project configuration
  is not read.
- The checker is experimental and does not promise full compatibility with
  TypeScript's compiler behavior.
- No diagnostics means success with no output. Warnings are printed; errors
  make the command fail.
- `pne <file.ts>` continues to transpile and execute without type checking.

## Verification

Check one valid source, one incompatible assignment, and one imported local
declaration, then run the CLI regression suite.
