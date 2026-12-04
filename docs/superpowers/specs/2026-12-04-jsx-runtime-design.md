# JSX and TSX runtime design

## Intent

Extend the existing Oxc source transformation so PNE can parse `.jsx` and
`.tsx` script files and execute their lowered JavaScript through V8.

## Goals

- Transform `.jsx` and `.tsx` in the same CLI path already used for TypeScript.
- Keep `.js`, `.ts`, `.mts`, and `.cts` behavior intact.
- Lower JSX to the classic `React.createElement` runtime by default, with
  Oxc's `@jsxRuntime automatic` pragma enabling static runtime imports.
- Preserve source-aware parse and transform diagnostics.

## Out of scope

This sprint does not bundle React, type-check TypeScript, or emit source maps.

## Approaches

1. Use Oxc's automatic JSX runtime by default. It emits imports from
   `react/jsx-runtime`, resolved through the module loader.
2. Use Oxc's classic JSX runtime by default. It emits `React.createElement`
   calls, which can execute when the script provides a `React` binding. Oxc's
   `@jsxRuntime automatic` pragma can opt into automatic imports.
3. Implement a PNE-owned JSX rewrite. That duplicates compiler behavior and
   creates a custom syntax implementation to maintain.

Use the classic Oxc runtime as the default to preserve existing scripts. Oxc's
file-level `@jsxRuntime automatic` pragma opts into automatic runtime imports;
the existing ESM loader resolves `react/jsx-runtime` or the package selected by
`@jsxImportSource`. Oxc's Rust transformer supplies both JSX lowering modes.

## Constraints and behavior

- `.jsx` and `.tsx` files are transformed before V8 starts and execute as ESM.
- JSX output references `React.createElement` and `React.Fragment` by default;
  scripts must define the required React binding.
- A leading `@jsxRuntime automatic` pragma generates static ESM imports. A
  leading `@jsxImportSource` pragma selects the runtime package.
- `.tsx` receives TypeScript syntax erasure and JSX lowering in the same pass.
- Transformation success does not imply TypeScript type correctness.

## Verification

Exercise both `.jsx` and `.tsx` through the CLI with a small `React`
implementation, and retain the TypeScript and JavaScript CLI regression suite.
