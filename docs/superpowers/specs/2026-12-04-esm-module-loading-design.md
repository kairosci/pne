# ESM module loading

## Intent

Load static JavaScript and transformed TypeScript/JSX imports when running a
file, using V8's native module graph and PNE's existing Node-style resolver.
This is the foundation for automatic JSX runtime imports.

## Goals

- Execute static `import` and `export` in `.mjs`, `.mts`, `.jsx`, and `.tsx`
  files, and in `.js` and `.ts` files whose nearest `package.json` has
  `"type": "module"`.
- Resolve relative files, package `exports`, and package `imports` with the
  existing `NodeModuleResolver` in import mode.
- Transform each loaded file with Oxc before compiling it as a V8 module.
- Cache compiled V8 modules by canonical path so cycles and repeated imports
  share one module identity.
- Preserve source paths in V8 module origins and surface resolution/compile
  failures as runtime diagnostics.
- Keep `pne eval` as script evaluation.
- Preserve the current classic-script path for `.cjs` and `.cts`; CommonJS
  `require` remains unsupported.

## Out of scope

CommonJS `require`, Node built-ins, JSON modules, dynamic `import()`, top-level
await, import attributes, and host async integration are not part of this
initial slice. Unsupported specifiers must fail explicitly.

## Approaches

1. Rewrite imports into concatenated scripts: rejected because it breaks ESM
   scope, live bindings, cycles, and module identity.
2. Use V8's `Module` API with a resolver callback and a canonical-path cache:
   selected because V8 owns the graph semantics and PNE already has a Node
   resolver for package conditions and path rules.
3. Implement a full Node loader including CommonJS and built-ins: deferred
   because it combines independent runtime APIs and needs host bindings not yet
   available.

## Constraints

- Keep module resolution in Rust and use `engine_core::module_graph`.
- Transform module source with the existing Oxc pipeline before V8 compilation.
- Do not change `pne eval` or introduce a subprocess.
- The loader must keep module source and V8 handles alive through graph
  instantiation and evaluation, including cycles.
