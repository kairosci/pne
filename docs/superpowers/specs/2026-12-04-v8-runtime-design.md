# V8 runtime milestone design

## Intent

Add the first executable JavaScript runtime milestone to PNE, using the V8 Rust
bindings behind the existing `engine_core::runtime::EngineBackend` contract.

## Goals

- Add a `v8-engine` crate that owns V8 platform and isolate integration while
  keeping `core` independent of the engine dependency.
- Run standard JavaScript in a persistent isolate and context through the
  existing runtime lifecycle.
- Add `pne eval <source>` and `pne <script>` entry points. `eval` prints the
  evaluated result; script execution reports output through a small
  `console.log`/`console.error` host binding.
- Apply the configured heap limit to V8. Initialize the process-wide V8
  platform once using the configured worker count, and report a configuration
  error if a later engine requests a different count.
- Return parse and execution exceptions as runtime errors and a failing CLI
  exit status.

## Out of scope

TypeScript transformation, Node built-in modules and bindings, package module
loading, timers and asynchronous event-loop integration, SEA bundling, and
cross-compilation remain later roadmap milestones.

## Approaches

1. Put the V8 implementation in `core`. This minimizes crate count but makes
   the generic runtime interfaces depend on the native engine.
2. Put the implementation in a separate `v8-engine` crate. This keeps the
   existing core interfaces generic and localizes the native dependency.

Use the second approach, as selected, and use the `v8` Rust bindings package
at a pinned version. V8 remains the explicit native engine dependency in the
project architecture.

## Constraints and behavior

- The V8 platform is process-global. The first engine initialization fixes its
  worker count; later initializations must match it.
- One runtime instance owns one isolate and context. Each execution compiles
  and runs source in that context so globals persist between calls.
- Script arguments and Node APIs are not provided in this milestone.
- V8's native library must be obtained or built for the host target during the
  Cargo build; cross-target support is not promised here.

## Verification

Build the workspace, then exercise `pne eval '1 + 2'`, a script using
`console.log`, a syntax error, a runtime exception, and a configured heap
limit. Existing non-runtime commands must continue to compile.

## Builder decisions

Use the existing `Runtime<Configured>::start` lifecycle and
`Runtime<Running<E>>::execute` API. Keep V8-specific details and conversions
inside `v8-engine`; keep CLI argument and file handling in `cli`.
