# TypeScript project configuration support

## Intent

Make `pne check <file.ts>` honor a nearby `tsconfig.json`, so checks use the
project's compiler options and source-file selection.

## Behavior

- Starting from the supplied source file's parent, find the nearest
  `tsconfig.json` while walking up the directory tree.
- When found, parse it through the pinned `tsr_tsoptions` APIs, including
  `extends`, `files`, `include`, and `exclude`; check the configured project.
- Resolve inherited configs and option paths relative to their owning config
  through the compiler's live filesystem host.
- Include config parsing diagnostics in the formatted output and fail when they
  contain errors.
- With no config, retain the current single-file check and default options.
- Do not emit files or change the runtime's TypeScript execution behavior.

## Approaches

1. Parse config options manually: rejected because it would silently omit
   inheritance, file globs, path conversion, and compiler diagnostics.
2. Use `tsr_tsoptions::get_parsed_command_line_of_config_file` with
   `tsr_compiler::CompilerConfigHost::new_live`: selected because this is the
   pinned compiler's complete config path and already supports the OS VFS.
3. Add a separate `--project` mode: deferred because automatic nearest-config
   discovery fits the current `pne check <file>` interface and requires no new
   CLI syntax.

## Limits

The checker remains experimental and may not match the full TypeScript
compiler. Project references are parsed by `tsr` but complete referenced
project checking remains outside this sprint.
