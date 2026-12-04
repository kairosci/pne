# Capability Map: SEA Bundling

## Assumptions to review

- SEA means a PNE executable that carries an application payload and can run without the original source tree.
- V1 should preserve PNE's existing ESM/CommonJS resolution, TypeScript transforms, and supported built-ins for bundled modules.
- The first build target is the current host platform. Cross-target SEA production can follow the existing release target matrix.
- Native addons and computed module specifiers remain outside the first version.

## Modules

| Module id | Responsibility | Depends on |
|---|---|---|
| `sea-format` | Versioned payload envelope, offset discovery, integrity check, and strict size/bounds validation | — |
| `sea-builder` | Resolve the app entry, collect the supported module graph and required package metadata/assets, and construct the payload | `sea-format` |
| `sea-bootstrap` | Detect an embedded payload at startup, expose its files through the existing module-loading path, and run the selected entry | `sea-format` |
| `sea-cli` | Provide the build command, combine the host PNE executable with the payload, and report build/runtime failures | `sea-builder`, `sea-bootstrap` |

Build order: `sea-format` → `sea-builder` → `sea-bootstrap` → `sea-cli`.

## Proposed V1 boundaries for approval

1. Include complete package directories needed by the resolved app graph, preserving package `exports`, JSON/text modules, and runtime-loaded relative files.
2. Unpack the payload into a unique private temporary directory and reuse the existing file loader; remove the directory after runtime shutdown.
3. Produce a host-platform executable in V1; defer cross-target SEA output while retaining the existing native release artifact matrix.
