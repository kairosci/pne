# TypeScript type checking implementation plan

## Objective

Add a standalone `pne check` command backed by the embedded `tsr` checker.

## Tasks

1. Pin the related `tsr` 0.4 crates and add them to the CLI dependencies.
2. Build a TypeScript program from the supplied source path using the OS file
   system and bundled standard library files.
3. Collect program, syntactic, and semantic diagnostics and format them with
   file names, positions, and diagnostic codes.
4. Add `pne check <file>` argument handling and error exit behavior.
5. Add CLI integration cases for valid code, a type mismatch, and local imports.
6. Document compiler version, command scope, and `tsconfig.json` limitation.
7. Run formatting, CLI tests, and clippy for the CLI target.

## Constraints

- Do not invoke a separate compiler process.
- Do not add checking to the normal TypeScript execution path.
- Pin the experimental checker version to avoid an unreviewed compatibility
  change.
