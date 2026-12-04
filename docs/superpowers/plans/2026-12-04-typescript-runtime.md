# TypeScript runtime implementation plan

## Objective

Transform `.ts`, `.mts`, and `.cts` script files to JavaScript before handing
them to the existing V8 runtime.

## Tasks

1. Add Oxc with parser, semantic, transformer, and codegen features to the CLI.
2. Add a CLI-local TypeScript transformation function that uses the source path
   for parsing and diagnostics, then returns generated JavaScript.
3. Select transformation by file extension in the script execution path while
   preserving JavaScript passthrough and UTF-8 errors.
4. Update the CLI help and README roadmap to describe TypeScript execution and
   the remaining `.tsx`/type-checking limitations.

## Constraints

- Keep `engine_core` and `v8-engine` independent of the TypeScript transformer.
- Do not add a subprocess requirement.
- Do not treat successful transpilation as type checking.

## Verification

- `cargo check -p cli`
- `cargo test -p cli --test e2e_javascript` (10 passed after JSX/TSX support
  was added; the suite includes TypeScript execution and diagnostics cases)
