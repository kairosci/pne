# PNE (Performant Node Engine)

PNE is a Rust workspace for package storage, package archive ingestion, lockfile
processing, module resolution, self-extracting applications, and a V8-backed
JavaScript runtime. Crate package names omit the `pne-` prefix: `core`, `cas`,
`tarball`, `lockfile`, `node-compat`, `sea`, `v8-engine`, and `cli`. The
executable remains `pne`.

## Current implementation

- `cas` hashes and streams files into a content-addressed store and rolls back
  partially published transactions after filesystem failures. It keeps published
  blobs read-only, verifies stored blob contents by streaming BLAKE3, rejects a
  reader configuration whose shard width differs from the layout observed under
  its published blob shards, and links with copy-on-write, hardlink, then copy
  strategies.
- `tarball` ingests gzip and Zstandard tar archives, checks SHA-512 integrity,
  rejects unsafe paths and unsupported entry types, and stages files in `cas`.
- `lockfile` parses single- and multi-document pnpm YAML package, snapshot, and importer dependency edges,
  stores unique dependency identities in a contiguous UTF-8 arena and edges as indexes,
  resolves dependency names to package keys
  and deterministic install order, exposes
  package integrity and tarball sources, inherits package metadata into peer-context
  snapshots, and provides validated package names and
  semantic version requirements. Dependency resolution supports npm aliases whose
  importer name differs from the package key recorded in the lockfile.
- `core` provides runtime typestate, a cross-thread one-shot task queue polled one
  task per turn, and filesystem-backed package resolution for relative imports,
  package `exports`, conditional exports, and package `imports`.
- `v8-engine` implements the `core` engine backend with a persistent V8 isolate and
  context. The process-wide V8 platform is initialized with the runtime worker count,
  and an optional heap limit is applied to each isolate. Host bindings include
  `console.log`, `console.error`, the initial `process` global, and the ESM
  `node:path`, `node:os`, `node:fs`, `node:url`, and `node:crypto` compatibility modules.
- `sea` builds self-extracting executables with `pne sea build <entry>
  <output>`. The application tree rooted at the nearest `package.json` is
  embedded after a copy of the PNE executable in a versioned payload with a JSON
  manifest, explicit lengths, and a BLAKE3 checksum. Reading validates the
  trailer, checksum, file bounds, and every relative path. At startup an
  embedded executable extracts the payload into a private temporary directory,
  runs the entry through the existing ESM/CommonJS loader, and removes the
  directory when execution ends. Invocation arguments remain in `process.argv`
  unchanged; the temporary extraction path is not injected as a script argument.
  Symbolic links are not embedded.
- `node-compat` contains streaming HTTP, synchronous and asynchronous filesystem
  operations, path, URL, operating-system, digest computation, integrity verification,
  host-independent POSIX and Windows lexical path operations, child-process
  spawning/output capture, current-process metadata snapshots, and isolated package
  lifecycle helpers.
  Lifecycle hooks receive a controlled `PATH`, package identity, and supported
  `npm_package_*` values derived from `bin`, `engines`, and `config` manifest fields.
  Install hooks also receive resolved archive, integrity, and optional-package metadata
  from the lockfile.
- `cli` provides `pne check <file.ts>` for explicit TypeScript type checking,
  `pne eval <source>` to evaluate JavaScript and print its result, and
  `pne <script> [args...]` to run UTF-8 files with console output. Script
  arguments are available in `process.argv`. `.ts`, `.mts`, `.cts`, `.tsx`,
  and `.jsx` files are transformed with Oxc before execution. TypeScript syntax is
  removed but not type-checked; JSX uses the classic `React.createElement` runtime
  by default, so scripts must define `React`. A leading `/** @jsxRuntime automatic */`
  selects Oxc's automatic runtime and emits imports from `react/jsx-runtime`;
  add `/** @jsxImportSource preact */` to select another runtime package. The
  imported runtime package must be resolvable from the project. `pne check` uses
  the pinned `tsr` 0.4.0 checker
  and honors the nearest `tsconfig.json`, including its project file selection
  and compiler options. Without a config it checks the supplied file
  with defaults. `.mjs` and `.mts` files, plus `.jsx` and `.tsx`, run as ESM;
  `.js` and `.ts` use ESM when the nearest `package.json` sets `type` to `module`.
  Static relative and package imports use V8's module loader. `pne eval` remains
  script evaluation; dynamic `import()` resolves relative to the current directory.
  ESM modules expose `import.meta.url` as a percent-encoded `file:` URL for
  files and the stable `builtin:` identity for built-in modules. File modules
  also expose `import.meta.filename` and `import.meta.dirname`; `import.meta.main`
  is true only for the ESM entrypoint. `import.meta.resolve(specifier)` returns
  a resolved file or builtin URL synchronously while its module graph is active.
  `.cjs` and `.cts`, plus `.js` and
  `.ts` in CommonJS package scope, execute in a CommonJS wrapper with synchronous
  `require` and `require.resolve`, relative/package resolution, `module.exports`, cycle-aware caching,
  and the `require` package-export condition. CommonJS can also require the
  `path`, `os`, `fs`, and `fs/promises` compatibility subsets and local JSON files. ESM JSON
  imports require `with { type: "json" }` and provide a default export. ESM
  import and CommonJS `require()` share the same mutable JSON object by canonical
  file path within one runtime; UTF-8
  `.txt` imports require `with { type: "text" }` and also provide a default
  export. ESM can
  default-import CommonJS modules and import statically detected names assigned
  through `exports.name`, `module.exports.name`, constant string keys,
  `Object.defineProperty`, `Object.defineProperties`, `Object.assign`, or a
  `module.exports` object literal.
  Those modules run with synchronous `require`, including
  relative/package dependencies, and share the CommonJS cache during graph
  evaluation. CommonJS `require()` can load synchronous ESM graphs and returns
  their namespace; graphs using top-level await cannot be required. Names created
  from runtime-computed expressions are not detected. Native addons and other built-ins are not supported. The initial `process`
  global and `node:process`/`process` builtin expose `pid`, POSIX `ppid`, `execPath`,
  `platform`, `arch`, `argv`, `execArgv`, `argv0`, `exitCode`, an environment snapshot, `cwd()`,
  `chdir()`, `uptime()`, and, on POSIX, `getuid()`, `geteuid()`, `getgid()`,
  `getegid()`, and `getgroups()`. `cpuUsage()` reports process CPU time in
  microseconds and accepts a previous reading to calculate a delta.
  `memoryUsage()` reports resident memory and V8 heap totals, used heap, and
  external memory; `memoryUsage.rss()` reports resident memory alone.
  `getActiveResourcesInfo()` lists active runtime timers and filesystem
  operations as `Timeout`, `FSReqCallback`, or `FSReqPromise` resources.
  `resourceUsage()` exposes POSIX process resource counters. `availableMemory()`
  reports free memory available to the process, while `constrainedMemory()`
  reports a known OS memory limit or zero;
  monotonic `hrtime()`/`hrtime.bigint()`. Assignments
  to `process.env` stay inside JavaScript and do not update the host environment.
  Script exit status follows the final integer value of `process.exitCode`.
  `process.nextTick` has a host queue drained before V8 Promise and `queueMicrotask` jobs.
  The `node:path`, `node:os`, `node:fs`, `node:fs/promises`, `node:events`, `node:assert`, `node:assert/strict`, `node:module`, `node:process`, `node:util`, `node:url`, `node:crypto`, `node:buffer`, `node:timers`, and `node:timers/promises` modules expose their documented ESM
  and CommonJS compatibility subsets. `node:fs` supports synchronous UTF-8 or
  Buffer reads, Buffer/string writes and appends, directory creation/listing, metadata, copying,
  readlink/realpath, rename, unlink, and existence checks. Its async subset has
  worker-backed Promise methods and callback-style counterparts for read/write,
  append, directory, metadata, link, copy, rename, access, and removal operations.
  The global `Buffer`
  and `node:buffer`/`buffer` modules support string and typed-array construction,
  zero-filled allocation, byte length, encoding checks, and UTF-8, hex, Base64,
  and Base64URL conversion. Allocations are capped at 16 MiB. The global
  `queueMicrotask` enqueues callbacks in V8's microtask queue. Global timers and
  `node:timers`/`timers` provide timeout and interval callbacks on the isolate
  thread; `node:timers/promises` provides Promise-based timeouts and immediates
  plus an interval async iterator. Runtime execution waits for active timers
  and registered host I/O operations to finish or be cancelled. ESM top-level await can wait on V8 microtasks and
  these timer promises and supported `node:fs/promises` operations; host I/O is
  dispatched on worker threads and Promise results are settled on the isolate
  thread. The initial filesystem Promise subset includes `readFile`, `writeFile`,
  `appendFile`, `mkdir`, `readdir`, `rename`, `unlink`, `copyFile`, `readlink`,
  `realpath`, `access`, `rm`, `rmdir`, `stat`, and `lstat`. The async metadata
  results expose `size`, `mtimeMs`, `isFile()`, `isDirectory()`, and
  `isSymbolicLink()`. Other Node built-ins,
  `node:events` exposes an `EventEmitter` with listener management, once listeners,
  error handling, and Promise-based `once`/`on` iteration. `on` supports abort,
  close events, and pause/resume backpressure watermarks. Dynamic imports work
  in scripts and active ESM/CommonJS graphs, including ESM top-level await.
  Script imports use the current directory as their module base. `node:module`
  exposes `createRequire`, `isBuiltin`, `builtinModules`, and
  `findPackageJSON(specifier, base)` for package manifest lookup. The latter
  accepts absolute filesystem paths or file URLs; relative and bare specifiers
  require an absolute containing-module base. Generated `require` functions expose `.resolve` for the same
  loader conditions.
  created require functions use the active module graph's loader. Broader async host integration
  remains incomplete. It also provides `pne install-tarball`
  for a verified archive and `pne install-locked-tarball` to obtain the archive source and integrity from pnpm
  lockfile data before extraction into a staged package directory. Local `file:`
  tarball URLs are decoded as filesystem paths, including percent-encoded spaces
  and reserved characters. If a registry resolution contains integrity but no
  tarball URL, PNE derives the package archive path from its lockfile identity and
  uses `npm_config_registry`, the project's `.npmrc` (including scoped registries),
  or npm's default registry. The `install-locked-tree` command installs an importer's
  transitively locked archive
  packages into a staged `.pnpm` virtual store, creates dependency links for each
  package and the importer, creates dependency `bin` links used by lifecycle scripts,
  links `link:` dependencies to workspace directories, and stages `node_modules` for
  every lockfile importer. It skips optional packages whose OS or CPU constraints reject
  the host. Publication runs lifecycle hooks as the final transaction step and removes
  all published trees if a hook fails.

The E2E suite exercises TypeScript checking, JavaScript evaluation, TypeScript and
JSX/TSX transformation, persistent runtime state, console output, syntax/runtime
errors, and script file failures. It also covers archive
ingestion through CAS publication, lockfile parsing in that workflow, integrity and
traversal rejection, transaction rollback after a deterministic filesystem failure,
compiled `pne` install commands including lifecycle hook cleanup, and filesystem
create/read/append/rename/remove workflows through `node-compat`.

Every install command requires `PNE_CAS_SHARD_WIDTH` to be set to an integer from
`1` through `16`. The chosen width determines the persistent CAS directory layout,
so reuse the same value whenever opening an existing store.

## Incomplete roadmap items

The first JavaScript execution milestone is implemented with V8. Oxc transforms
`.ts`, `.mts`, `.cts`, `.tsx`, and `.jsx` source files; `pne check` uses `tsr` 0.4.0
for explicit TypeScript checks and discovers the nearest project `tsconfig.json`.
ESM modules can import the `node:path`/`path` compatibility module, including
`join`, `normalize`, `basename`, `dirname`, `extname`, `isAbsolute`, `resolve`,
`relative`, `parse`, and `format`. The `node:os`/`os` module exposes `platform`,
`arch`, `machine`, `hostname`, `type`, `release`, `version`, `endianness`, `EOL`, `devNull`, `tmpdir`, `homedir`, and
`availableParallelism`, `freemem`, `totalmem`, `uptime`, and `userInfo()`; `loadavg()` returns the system one-, five-, and
fifteen-minute averages, or zeroes on Windows. `tmpdir()` follows Node's
platform-specific environment-variable precedence and removes trailing
separators. `homedir()` falls back to the POSIX user database or Windows home
drive/path variables when its preferred environment variable is unset.
`node:fs`/`fs`
exposes synchronous UTF-8 or Buffer file reads, Buffer/string writes and appends, directory operations,
metadata, copying, readlink/realpath, rename, unlink, and existence checks.
The `node:url`/`url` module exposes URL parsing with an optional base, file URL to
path conversion, and path to file URL conversion. The `node:crypto`/`crypto`
module exposes `createHash`, `createHmac`, and `getHashes` for SHA-256/384/512
and BLAKE3 where applicable. Hash and HMAC input accepts strings and typed arrays.
`digest()` returns a Buffer by default, with hexadecimal, Base64, and Base64URL
string encodings available.
The `node:fs` module also exposes the same async API as `fs.promises`; the
`node:fs/promises`/`fs/promises` module exposes worker-backed file operations:
`readFile`, `writeFile`, `appendFile`, `mkdir`, `readdir`, `rename`, `unlink`,
`copyFile`, `readlink`, `realpath`, `access`, `rm`, `rmdir`, `stat`, and `lstat`.
Async `stat` results expose `size`, `mtimeMs`, and the `isFile()`,
`isDirectory()`, and `isSymbolicLink()` type checks. `node:events` exposes an
`EventEmitter` with listener management, once listeners, error handling, Promise
`once`, and abortable `on` async iteration with `highWaterMark`/`lowWaterMark`
pause/resume support.
`node:assert` and `node:assert/strict` provide callable assertion functions,
strict and loose equality checks, deep equality for common objects and typed
arrays, throw/rejection assertions, and `AssertionError`.
`node:util` exposes `promisify`, `callbackify`, `format`, `formatWithOptions`,
`inspect`, `inherits`, `isDeepStrictEqual`, `stripVTControlCharacters`,
`toUSVString`, and common `types.is*` predicates for callback/Promise adaptation.
`node:module` exposes `createRequire`, `isBuiltin`, `builtinModules`, and
`findPackageJSON`; package manifest lookup supports absolute paths and
base-relative filesystem and package specifiers.
`node:process` also exposes `uptime()`, `hrtime()`, and `hrtime.bigint()` using a
monotonic host clock. `execArgv` is currently empty because PNE does not accept Node runtime flags. Broader `node:process` compatibility remains incomplete.
Broader checker compatibility and full project-reference checking remain incomplete.
Other runtime milestones include remaining Node bindings and built-ins (the
`node:path`, `node:os`, `node:fs`, `node:fs/promises`, `node:events`, `node:assert`, `node:assert/strict`, `node:process`, `node:util`, `node:url`, `node:crypto`, `node:buffer`, `node:timers`, and `node:timers/promises` surfaces are initial compatibility subsets),
remaining ESM/CommonJS cache interoperability beyond JSON modules, native addons,
complete asynchronous ESM evaluation, and broader host async integration
(filesystem promises have an initial worker-backed subset). Cross-target SEA
output and native-addon support inside SEA payloads remain later work. Startup
and V8 runtime benchmarks now cover cold CLI startup, runtime instance
initialization, script compilation/execution, and ESM compilation/linking/execution.
Tag builds package release artifacts for eight targets into a draft GitHub
release; final publication remains a manual action.
V8 is a native C++ engine exposed through Rust bindings. The architecture decision
is to keep all PNE-owned engine integration and runtime policy in Rust and treat V8 as the explicit
third-party engine dependency named in the roadmap. If “pure Rust” also forbids the
engine implementation itself from containing C++, that requirement conflicts with
the V8 deliverable; this boundary is explicit and no alternate engine is substituted.

The current Zstandard adapter still reaches the native `zstd-sys` dependency. A pure
Rust decoder is available but has not yet been integrated, so the adapter does not
yet satisfy the pure-Rust constraint. HTTPS fetching currently uses `ureq` with its
`ring` TLS provider, which also includes platform-specific native code. The workspace
is not yet fully compliant with a strict no-native-code interpretation of the
pure-Rust constraint.

## Development checks

```text
cargo fmt --all -- --check
cargo test --workspace --tests --offline
cargo clippy --workspace --all-targets --offline -- -D warnings
RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps --offline
```

The `cli` crate includes a Criterion cold-process benchmark comparing `pne --version`
and `node --version`. Build PNE and run it with:

```text
cargo build --release -p cli --bin pne
cargo bench -p cli --bench startup
```

Set `PNE_EXECUTABLE` to select the PNE binary and `NODE` to select Node when either is
not on the expected path. This measures executable startup only; `--version` exits
without initializing V8, so it does not measure JavaScript runtime startup.
The `v8-engine` crate includes a separate Criterion benchmark for V8 runtime
instance initialization and repeated script and ESM compilation/execution:

```text
cargo bench -p v8-engine --bench runtime
```

Pushing a `v*` tag builds archives for Linux GNU and musl (x86-64 and ARM64),
macOS (Intel and Apple Silicon), and Windows (x86-64 and ARM64). The workflow
adds a `SHA256SUMS` file and creates a draft GitHub release for review before
publication.
