# JSON ESM and CommonJS Cache Design

## Intent

Reuse the same mutable JavaScript object when a `.json` file is imported as an
ESM JSON module and loaded through CommonJS `require()` in one runtime context.
Node documents this shared cache behavior to avoid duplicating objects across
the two module systems.

## Scope

- Keep the required `with { type: "json" }` attribute and the default-only ESM
  export.
- Key the shared cache by the canonical filesystem path already used as module
  identity.
- Preserve JSON parse errors and CommonJS `module.exports` behavior.
- Do not add or run tests in this increment, per the standing workspace
  instruction; verify through formatting, compilation, Clippy, and docs.

## Approaches

1. Keep generated ESM and CommonJS JSON source independent. This is simplest
   but preserves the current observable identity mismatch.
2. Share a cache in the Rust loader. This cannot preserve JavaScript object
   identity across V8's separate ESM and CommonJS execution paths.
3. Store JSON values in one runtime-context JavaScript cache keyed by canonical
   path; have both generated source forms retrieve or initialize the entry.
   This is the selected approach because both module systems execute in the
   same V8 context and receive the same object reference.

## Boundaries

The cache lives for the lifetime of a V8 context. It remains mutable, uses
canonical paths, and is shared only inside that runtime. Named JSON exports,
custom loader hooks, and cross-runtime caches are out of scope.
