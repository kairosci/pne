//! Promise based filesystem bindings backed by host worker threads.

use engine_core::runtime::RuntimeError;

pub(super) const OPERATIONS: [&str; 15] = [
    "readFile",
    "writeFile",
    "appendFile",
    "mkdir",
    "readdir",
    "rename",
    "unlink",
    "copyFile",
    "readlink",
    "realpath",
    "access",
    "rm",
    "rmdir",
    "stat",
    "lstat",
];

const CALLBACK_FACTORY_SOURCE: &str = r#"
(method => (...args) => {
  const callback = args.pop();
  if (typeof callback !== "function") throw new TypeError(`${method} callback must be a function`);
  globalThis.__pneFsCallbackPromises(method, ...args).then(
    value => callback(null, value),
    error => callback(error)
  );
})
"#;

/// Installs the internal async filesystem dispatcher used by builtin module shims.
pub(super) fn install(
    scope: &mut v8::PinScope,
    global: v8::Local<v8::Object>,
) -> Result<(), RuntimeError> {
    let function = v8::Function::builder(fs_promises_callback)
        .build(scope)
        .ok_or_else(|| {
            RuntimeError::Engine("could not create node:fs/promises adapter".to_owned())
        })?;
    let name = v8::String::new(scope, "__pneFsPromises").ok_or_else(|| {
        RuntimeError::Engine("could not allocate node:fs/promises name".to_owned())
    })?;
    if !global
        .set(scope, name.into(), function.into())
        .unwrap_or(false)
    {
        return Err(RuntimeError::Engine(
            "could not install node:fs/promises adapter".to_owned(),
        ));
    }
    let callback_function = v8::Function::builder(fs_callback_dispatcher)
        .build(scope)
        .ok_or_else(|| {
            RuntimeError::Engine("could not create callback filesystem adapter".to_owned())
        })?;
    let callback_name = v8::String::new(scope, "__pneFsCallbackPromises").ok_or_else(|| {
        RuntimeError::Engine("could not allocate callback filesystem adapter name".to_owned())
    })?;
    if !global
        .set(scope, callback_name.into(), callback_function.into())
        .unwrap_or(false)
    {
        return Err(RuntimeError::Engine(
            "could not install callback filesystem adapter".to_owned(),
        ));
    }
    let source = v8::String::new(scope, CALLBACK_FACTORY_SOURCE)
        .ok_or_else(|| RuntimeError::Engine("could not allocate fs callback factory".to_owned()))?;
    let script = v8::Script::compile(scope, source, None)
        .ok_or_else(|| RuntimeError::Engine("could not compile fs callback factory".to_owned()))?;
    let factory = script.run(scope).ok_or_else(|| {
        RuntimeError::Engine("could not initialize fs callback factory".to_owned())
    })?;
    let name = v8::String::new(scope, "__pneFsCallbackFactory").ok_or_else(|| {
        RuntimeError::Engine("could not allocate fs callback factory name".to_owned())
    })?;
    if global.set(scope, name.into(), factory).unwrap_or(false) {
        Ok(())
    } else {
        Err(RuntimeError::Engine(
            "could not install fs callback factory".to_owned(),
        ))
    }
}

/// Returns CommonJS exports for `fs/promises`.
pub(super) fn commonjs_exports<'s>(
    scope: &mut v8::PinScope<'s, '_>,
) -> Result<v8::Local<'s, v8::Object>, String> {
    let exports = v8::Object::new(scope);
    for operation in OPERATIONS {
        let data = v8::String::new(scope, operation)
            .ok_or_else(|| "could not allocate fs/promises method".to_owned())?;
        let function = v8::Function::builder(fs_promises_callback)
            .data(data.into())
            .build(scope)
            .ok_or_else(|| format!("could not create fs/promises.{operation}"))?;
        let key = v8::String::new(scope, operation)
            .ok_or_else(|| "could not allocate fs/promises property".to_owned())?;
        if !exports
            .set(scope, key.into(), function.into())
            .unwrap_or(false)
        {
            return Err(format!("could not install fs/promises.{operation}"));
        }
    }
    Ok(exports)
}

/// Returns callback-style `fs` methods for CommonJS and ESM shims.
pub(super) fn callback_exports<'s>(
    scope: &mut v8::PinScope<'s, '_>,
) -> Result<v8::Local<'s, v8::Object>, String> {
    let global = scope.get_current_context().global(scope);
    let name = v8::String::new(scope, "__pneFsCallbackFactory")
        .ok_or_else(|| "could not allocate fs callback factory name".to_owned())?;
    let factory = global
        .get(scope, name.into())
        .and_then(|value| v8::Local::<v8::Function>::try_from(value).ok())
        .ok_or_else(|| "fs callback factory is unavailable".to_owned())?;
    let exports = v8::Object::new(scope);
    for operation in OPERATIONS {
        let name = v8::String::new(scope, operation)
            .ok_or_else(|| "could not allocate callback method name".to_owned())?;
        let arguments = [name.into()];
        let function = factory
            .call(scope, v8::undefined(scope).into(), &arguments)
            .and_then(|value| v8::Local::<v8::Function>::try_from(value).ok())
            .ok_or_else(|| format!("could not create fs.{operation} callback"))?;
        let key = v8::String::new(scope, operation)
            .ok_or_else(|| "could not allocate callback method property".to_owned())?;
        if !exports
            .set(scope, key.into(), function.into())
            .unwrap_or(false)
        {
            return Err(format!("could not install fs.{operation} callback"));
        }
    }
    Ok(exports)
}

#[allow(clippy::needless_pass_by_value)]
fn fs_promises_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    result: v8::ReturnValue,
) {
    dispatch_fs_operation(
        scope,
        arguments,
        result,
        crate::node_timers::IoResourceType::Promise,
    );
}

#[allow(clippy::needless_pass_by_value)]
fn fs_callback_dispatcher(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    result: v8::ReturnValue,
) {
    dispatch_fs_operation(
        scope,
        arguments,
        result,
        crate::node_timers::IoResourceType::Callback,
    );
}

#[allow(clippy::needless_pass_by_value)]
fn dispatch_fs_operation(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
    resource_type: crate::node_timers::IoResourceType,
) {
    let (operation, offset) = if arguments.data().is_string() {
        (
            arguments
                .data()
                .to_string(scope)
                .map(|s| s.to_rust_string_lossy(scope)),
            0,
        )
    } else {
        (
            arguments
                .get(0)
                .to_string(scope)
                .map(|s| s.to_rust_string_lossy(scope)),
            1,
        )
    };
    let Some(operation) = operation else {
        throw_error(scope, "fs/promises operation is missing");
        return;
    };
    let Some(path) = arguments
        .get(offset)
        .to_string(scope)
        .map(|s| s.to_rust_string_lossy(scope))
    else {
        throw_error(scope, "fs/promises expects a path");
        return;
    };
    let work: Box<dyn FnOnce() -> Result<crate::node_timers::IoValue, String> + Send> =
        match operation.as_str() {
            "readFile" => {
                let encoding = read_encoding(scope, arguments.get(offset + 1));
                Box::new(move || {
                    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
                    if let Some(encoding) = encoding {
                        crate::node_buffer::encode_bytes(&bytes, &encoding)
                            .map(crate::node_timers::IoValue::String)
                            .ok_or_else(|| format!("unsupported file encoding: {encoding}"))
                    } else {
                        Ok(crate::node_timers::IoValue::Bytes(bytes))
                    }
                })
            }
            "writeFile" | "appendFile" => {
                let encoding = read_encoding(scope, arguments.get(offset + 2))
                    .unwrap_or_else(|| "utf8".to_owned());
                let Some(contents) = crate::node_buffer::bytes_from_value(
                    scope,
                    arguments.get(offset + 1),
                    &encoding,
                ) else {
                    throw_error(scope, "file contents must be a string or typed array");
                    return;
                };
                let append = operation == "appendFile";
                Box::new(move || {
                    let result = if append {
                        use std::io::Write;
                        std::fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(path)
                            .and_then(|mut file| file.write_all(&contents))
                    } else {
                        std::fs::write(path, contents)
                    };
                    result
                        .map(|()| crate::node_timers::IoValue::Undefined)
                        .map_err(|e| e.to_string())
                })
            }
            "mkdir" => {
                let recursive = arguments
                    .get(offset + 1)
                    .to_object(scope)
                    .and_then(|options| {
                        let key = v8::String::new(scope, "recursive")?;
                        options.get(scope, key.into())
                    })
                    .is_some_and(|value| value.boolean_value(scope));
                Box::new(move || {
                    let result = if recursive {
                        std::fs::create_dir_all(path)
                    } else {
                        std::fs::create_dir(path)
                    };
                    result
                        .map(|()| crate::node_timers::IoValue::Undefined)
                        .map_err(|e| e.to_string())
                })
            }
            "readdir" => Box::new(move || {
                let entries = std::fs::read_dir(path).map_err(|e| e.to_string())?;
                let mut names = Vec::new();
                for entry in entries {
                    names.push(
                        entry
                            .map_err(|e| e.to_string())?
                            .file_name()
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
                Ok(crate::node_timers::IoValue::Strings(names))
            }),
            "rename" => {
                let Some(to) = arguments
                    .get(offset + 1)
                    .to_string(scope)
                    .map(|s| s.to_rust_string_lossy(scope))
                else {
                    throw_error(scope, "rename expects a destination path");
                    return;
                };
                Box::new(move || {
                    std::fs::rename(path, to)
                        .map(|()| crate::node_timers::IoValue::Undefined)
                        .map_err(|e| e.to_string())
                })
            }
            "unlink" => Box::new(move || {
                std::fs::remove_file(path)
                    .map(|()| crate::node_timers::IoValue::Undefined)
                    .map_err(|e| e.to_string())
            }),
            "copyFile" => {
                let Some(to) = arguments
                    .get(offset + 1)
                    .to_string(scope)
                    .map(|s| s.to_rust_string_lossy(scope))
                else {
                    throw_error(scope, "copyFile expects a destination path");
                    return;
                };
                Box::new(move || {
                    std::fs::copy(path, to)
                        .map(|_| crate::node_timers::IoValue::Undefined)
                        .map_err(|e| e.to_string())
                })
            }
            "readlink" => Box::new(move || {
                std::fs::read_link(path)
                    .map(|target| {
                        crate::node_timers::IoValue::String(target.to_string_lossy().into_owned())
                    })
                    .map_err(|e| e.to_string())
            }),
            "realpath" => Box::new(move || {
                std::fs::canonicalize(path)
                    .map(|target| {
                        crate::node_timers::IoValue::String(target.to_string_lossy().into_owned())
                    })
                    .map_err(|e| e.to_string())
            }),
            "access" => Box::new(move || {
                std::fs::metadata(path)
                    .map(|_| crate::node_timers::IoValue::Undefined)
                    .map_err(|e| e.to_string())
            }),
            "stat" | "lstat" => {
                let follow_links = operation == "stat";
                Box::new(move || {
                    let metadata = if follow_links {
                        std::fs::metadata(path)
                    } else {
                        std::fs::symlink_metadata(path)
                    }
                    .map_err(|e| e.to_string())?;
                    let file_type = metadata.file_type();
                    let modified_ms = metadata
                        .modified()
                        .ok()
                        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                        .map_or(0.0, |duration| duration.as_secs_f64() * 1_000.0);
                    Ok(crate::node_timers::IoValue::Stats(
                        crate::node_timers::FileStats {
                            size: metadata.len(),
                            modified_ms,
                            is_file: file_type.is_file(),
                            is_directory: file_type.is_dir(),
                            is_symlink: file_type.is_symlink(),
                        },
                    ))
                })
            }
            "rm" | "rmdir" => {
                let options = arguments.get(offset + 1).to_object(scope);
                let recursive = options
                    .and_then(|options| {
                        let key = v8::String::new(scope, "recursive")?;
                        options.get(scope, key.into())
                    })
                    .is_some_and(|value| value.boolean_value(scope));
                let force = arguments
                    .get(offset + 1)
                    .to_object(scope)
                    .and_then(|options| {
                        let key = v8::String::new(scope, "force")?;
                        options.get(scope, key.into())
                    })
                    .is_some_and(|value| value.boolean_value(scope));
                let directory = operation == "rmdir";
                Box::new(move || {
                    let result = if directory {
                        if recursive {
                            std::fs::remove_dir_all(path)
                        } else {
                            std::fs::remove_dir(path)
                        }
                    } else if recursive {
                        std::fs::remove_dir_all(path)
                    } else {
                        std::fs::remove_file(path)
                    };
                    if force
                        && result
                            .as_ref()
                            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
                    {
                        return Ok(crate::node_timers::IoValue::Undefined);
                    }
                    result
                        .map(|()| crate::node_timers::IoValue::Undefined)
                        .map_err(|e| e.to_string())
                })
            }
            _ => {
                throw_error(scope, "unsupported fs/promises operation");
                return;
            }
        };
    let Some(resolver) = v8::PromiseResolver::new(scope) else {
        throw_error(scope, "could not create filesystem promise");
        return;
    };
    match crate::node_timers::queue_io(scope, resolver, resource_type, work) {
        Ok(promise) => result.set(promise.into()),
        Err(error) => throw_error(scope, &error),
    }
}

fn read_encoding(scope: &mut v8::PinScope, options: v8::Local<v8::Value>) -> Option<String> {
    if options.is_string() {
        return options
            .to_string(scope)
            .map(|s| s.to_rust_string_lossy(scope));
    }
    let options = options.to_object(scope)?;
    let key = v8::String::new(scope, "encoding")?;
    let encoding = options.get(scope, key.into())?;
    (!encoding.is_null_or_undefined())
        .then(|| {
            encoding
                .to_string(scope)
                .map(|s| s.to_rust_string_lossy(scope))
        })
        .flatten()
}

fn throw_error(scope: &mut v8::PinScope, message: &str) {
    if let Some(message) = v8::String::new(scope, message) {
        scope.throw_exception(v8::Exception::error(scope, message));
    }
}
