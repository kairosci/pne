# JSX and TSX runtime implementation plan

## Objective

Add `.jsx` and `.tsx` source transformation to the CLI using Oxc's classic JSX
runtime by default, with automatic runtime imports enabled by file pragma.

## Tasks

1. Add end-to-end CLI cases for `.jsx` and `.tsx` execution.
2. Rename the TypeScript-only transform module to reflect its source-transform
   role and select `.jsx`/`.tsx` files for transformation.
3. Configure Oxc to emit classic `React.createElement` calls.
4. Route automatic runtime imports through the ESM module loader and support
   Oxc's `@jsxImportSource` selection.
5. Update README and the roadmap to describe both runtimes and their defaults.
6. Verify classic and automatic JSX execution through the CLI.

## Constraints

- Keep the transformation in the CLI; `core` and `v8-engine` remain unchanged.
- Do not add a React dependency or a subprocess.
- Do not type-check TypeScript.
