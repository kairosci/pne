# PNE monorepo capability

## Capability

PNE should let maintainers run JavaScript, inspect lockfiles, and install the
dependencies for selected packages in large pnpm workspaces, while preserving
pnpm's importer identities, workspace links, and package resolution behavior.
It should be possible to evaluate PNE in pnpm's own repository without treating
it as a replacement for pnpm or Node.js.

## Constraints

- Preserve each lockfile importer as an independent project with its own
  dependency edges and workspace-relative path.
- Deduplicate shared registry packages when preparing multiple importers.
- Keep workspace links within the project root and publish staged installs
  atomically; failures must not leave a partial workspace installation.
- Keep package resolution and runtime policy in Rust.
- Report unsupported lockfile fields and formats with actionable diagnostics.
- Establish performance budgets from repeatable measurements before promising
  support limits or throughput.

## Implementation contract

- **Actors:** pnpm contributors and maintainers running PNE in a pnpm checkout
  or another pnpm workspace.
- **Surfaces:** pnpm lockfile parsing, importer selection, workspace dependency
  links, package resolution, TypeScript project configuration, and CLI startup.
- **Inputs:** a project root, `pnpm-lock.yaml`, a selected importer, and package
  sources whose integrity is recorded in the lockfile.
- **Success:** the requested importer graph is resolved deterministically;
  shared packages are installed once; local workspace dependencies point to the
  intended package directories; all selected importers receive their staged
  dependency links.
- **Failure:** malformed lockfiles, missing importers, blocked exports, invalid
  workspace paths, or failed lifecycle hooks produce diagnostics and leave no
  partially published install tree.
- **Verification:** test at least 1,000 importers with 20 edges each, exercise a
  real pnpm lockfile, and track parser time and memory at 250, 1,000, and 5,000
  synthetic importers. Keep the test and benchmark fixtures generated so they
  remain reproducible and do not vendor pnpm's lockfile.

## Non-goals

- Reimplement pnpm's package manager or task runner.
- Claim complete Node.js compatibility or replace Node.js for package lifecycle
  scripts.
- Guarantee support for every pnpm feature based on parser acceptance alone.
- Establish universal performance claims from a single host benchmark.

## Open questions

- Which pnpm commands or internal workflows should PNE support first?
- What are representative upper bounds for importer count, package count, and
  lockfile size in target repositories?
- What peak RSS and p95 startup budgets matter on CI workers?
- Which TypeScript project-reference layouts are required for pnpm packages?
