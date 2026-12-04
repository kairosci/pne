//! Synchronous filesystem bindings for the initial `node:fs` surface.

use engine_core::runtime::RuntimeError;

/// Installs the internal filesystem dispatcher used by builtin module shims.
pub(super) fn install(
    scope: &mut v8::PinScope,
    global: v8::Local<v8::Object>,
) -> Result<(), RuntimeError> {
    let function = v8::Function::builder(fs_callback)
        .build(scope)
        .ok_or_else(|| RuntimeError::Engine("could not create node:fs adapter".to_owned()))?;
    let name = v8::String::new(scope, "__pneFs")
        .ok_or_else(|| RuntimeError::Engine("could not allocate node:fs name".to_owned()))?;
    if global
        .set(scope, name.into(), function.into())
        .unwrap_or(false)
    {
        Ok(())
    } else {
        Err(RuntimeError::Engine(
            "could not install node:fs adapter".to_owned(),
        ))
    }
}

/// Builds the CommonJS exports object for `require("fs")`.
pub(super) fn create_commonjs_exports<'s>(
    scope: &mut v8::PinScope<'s, '_>,
) -> Result<v8::Local<'s, v8::Object>, String> {
    let exports = v8::Object::new(scope);
    for operation in operations() {
        let name = v8::String::new(scope, operation)
            .ok_or_else(|| "could not allocate node:fs method name".to_owned())?;
        let function = v8::Function::builder(fs_callback)
            .data(name.into())
            .build(scope)
            .ok_or_else(|| format!("could not create fs.{operation}"))?;
        let property = v8::String::new(scope, operation)
            .ok_or_else(|| "could not allocate node:fs property name".to_owned())?;
        if !exports
            .set(scope, property.into(), function.into())
            .unwrap_or(false)
        {
            return Err(format!("could not install fs.{operation}"));
        }
    }
    let callbacks = crate::node_fs_promises::callback_exports(scope)?;
    for operation in crate::node_fs_promises::OPERATIONS {
        let key = v8::String::new(scope, operation)
            .ok_or_else(|| "could not allocate callback-style fs property".to_owned())?;
        let value = callbacks
            .get(scope, key.into())
            .ok_or_else(|| format!("fs.{operation} callback is missing"))?;
        if !exports.set(scope, key.into(), value).unwrap_or(false) {
            return Err("could not install callback-style fs methods".to_owned());
        }
    }
    let promises = crate::node_fs_promises::commonjs_exports(scope)?;
    let promises_name = v8::String::new(scope, "promises")
        .ok_or_else(|| "could not allocate fs.promises property".to_owned())?;
    if !exports
        .set(scope, promises_name.into(), promises.into())
        .unwrap_or(false)
    {
        return Err("could not install fs.promises".to_owned());
    }
    Ok(exports)
}

fn operations() -> [&'static str; 13] {
    [
        "readFileSync",
        "writeFileSync",
        "appendFileSync",
        "mkdirSync",
        "readdirSync",
        "statSync",
        "lstatSync",
        "copyFileSync",
        "readlinkSync",
        "realpathSync",
        "renameSync",
        "unlinkSync",
        "existsSync",
    ]
}

#[allow(clippy::needless_pass_by_value)]
fn fs_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    let (operation, offset) = if arguments.data().is_string() {
        let Some(operation) = arguments
            .data()
            .to_string(scope)
            .map(|value| value.to_rust_string_lossy(scope))
        else {
            throw_error(scope, "node:fs operation is missing");
            return;
        };
        (operation, 0)
    } else {
        let Some(operation) = arguments
            .get(0)
            .to_string(scope)
            .map(|value| value.to_rust_string_lossy(scope))
        else {
            throw_error(scope, "node:fs operation is missing");
            return;
        };
        (operation, 1)
    };
    let Some(path) = argument_string(scope, &arguments, offset) else {
        throw_error(scope, "node:fs expects a path");
        return;
    };
    let outcome = match operation.as_str() {
        "readFileSync" => match node_compat::fs::read_file(&path) {
            Ok(bytes) => {
                if let Some(encoding) = read_encoding(scope, &arguments, offset + 1) {
                    let Some(contents) = crate::node_buffer::encode_bytes(&bytes, &encoding) else {
                        throw_error(scope, "readFileSync encoding is unsupported");
                        return;
                    };
                    if let Some(value) = v8::String::new(scope, &contents) {
                        result.set(value.into());
                    }
                } else if let Some(buffer) = crate::node_buffer::from_bytes(scope, bytes) {
                    result.set(buffer);
                } else {
                    throw_error(scope, "could not create Buffer from file contents");
                }
                return;
            }
            Err(error) => Err(error.to_string()),
        },
        "writeFileSync" | "appendFileSync" => {
            let encoding =
                read_encoding(scope, &arguments, offset + 2).unwrap_or_else(|| "utf8".to_owned());
            let Some(contents) =
                crate::node_buffer::bytes_from_value(scope, arguments.get(offset + 1), &encoding)
            else {
                throw_error(
                    scope,
                    "node:fs file contents must be a string or typed array",
                );
                return;
            };
            let result = if operation == "writeFileSync" {
                node_compat::fs::write_file(&path, contents)
            } else {
                node_compat::fs::append_file(&path, contents)
            };
            result.map_err(|error| error.to_string())
        }
        "mkdirSync" => {
            let recursive = arguments
                .get(offset + 1)
                .to_object(scope)
                .and_then(|options| {
                    let key = v8::String::new(scope, "recursive")?;
                    options.get(scope, key.into())
                })
                .is_some_and(|value| value.boolean_value(scope));
            let result = if recursive {
                node_compat::fs::create_directory(&path)
            } else {
                node_compat::fs::create_directory_single(&path)
            };
            result.map_err(|error| error.to_string())
        }
        "readdirSync" => match node_compat::fs::read_directory(&path) {
            Ok(entries) => {
                let Ok(length) = i32::try_from(entries.len()) else {
                    throw_error(scope, "directory entry count exceeds the V8 array limit");
                    return;
                };
                let array = v8::Array::new(scope, length);
                for (index, entry) in entries.iter().enumerate() {
                    let Ok(index) = u32::try_from(index) else {
                        throw_error(scope, "directory entry index exceeds the V8 array limit");
                        return;
                    };
                    let Some(name) = v8::String::new(scope, &entry.name) else {
                        throw_error(scope, "could not allocate directory entry name");
                        return;
                    };
                    if !array.set_index(scope, index, name.into()).unwrap_or(false) {
                        throw_error(scope, "could not populate directory entries");
                        return;
                    }
                }
                result.set(array.into());
                return;
            }
            Err(error) => Err(error.to_string()),
        },
        "statSync" | "lstatSync" => {
            let metadata = if operation == "statSync" {
                node_compat::fs::metadata_follow(&path)
            } else {
                node_compat::fs::metadata(&path)
            };
            match metadata {
                Ok(metadata) => {
                    let stats = v8::Object::new(scope);
                    let file_type = metadata.file_type();
                    let size = v8::Number::new(scope, metadata.len() as f64);
                    let Some(size_name) = v8::String::new(scope, "size") else {
                        throw_error(scope, "could not allocate stat size property");
                        return;
                    };
                    let _ = stats.set(scope, size_name.into(), size.into());
                    for (name, value) in [
                        ("isFile", file_type.is_file()),
                        ("isDirectory", file_type.is_dir()),
                        ("isSymbolicLink", file_type.is_symlink()),
                    ] {
                        let method = v8::Function::builder(stat_type_callback)
                            .data(v8::Boolean::new(scope, value).into())
                            .build(scope);
                        let (Some(property), Some(method)) = (v8::String::new(scope, name), method)
                        else {
                            throw_error(scope, "could not create stat type method");
                            return;
                        };
                        let _ = stats.set(scope, property.into(), method.into());
                    }
                    result.set(stats.into());
                    return;
                }
                Err(error) => Err(error.to_string()),
            }
        }
        "copyFileSync" => {
            let Some(destination) = argument_string(scope, &arguments, offset + 1) else {
                throw_error(scope, "copyFileSync expects a destination path");
                return;
            };
            node_compat::fs::copy_file(&path, destination)
                .map(|_| ())
                .map_err(|error| error.to_string())
        }
        "readlinkSync" => match node_compat::fs::read_link(&path) {
            Ok(target) => {
                if let Some(target) = v8::String::new(scope, &target.to_string_lossy()) {
                    result.set(target.into());
                }
                return;
            }
            Err(error) => Err(error.to_string()),
        },
        "realpathSync" => match node_compat::fs::canonicalize(&path) {
            Ok(target) => {
                if let Some(target) = v8::String::new(scope, &target.to_string_lossy()) {
                    result.set(target.into());
                }
                return;
            }
            Err(error) => Err(error.to_string()),
        },
        "renameSync" => {
            let Some(destination) = argument_string(scope, &arguments, offset + 1) else {
                throw_error(scope, "renameSync expects a destination path");
                return;
            };
            node_compat::fs::rename(&path, destination).map_err(|error| error.to_string())
        }
        "unlinkSync" => node_compat::fs::remove_file(&path).map_err(|error| error.to_string()),
        "existsSync" => {
            result.set(v8::Boolean::new(scope, std::path::Path::new(&path).exists()).into());
            return;
        }
        _ => {
            throw_error(scope, "unknown node:fs operation");
            return;
        }
    };
    if let Err(error) = outcome {
        throw_error(scope, &error);
    }
}

#[allow(clippy::needless_pass_by_value)]
fn stat_type_callback(
    _scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    result.set(arguments.data());
}

fn argument_string(
    scope: &mut v8::PinScope,
    arguments: &v8::FunctionCallbackArguments,
    index: i32,
) -> Option<String> {
    arguments
        .get(index)
        .to_string(scope)
        .map(|value| value.to_rust_string_lossy(scope))
}

fn read_encoding(
    scope: &mut v8::PinScope,
    arguments: &v8::FunctionCallbackArguments,
    index: i32,
) -> Option<String> {
    let value = arguments.get(index);
    if value.is_string() {
        return value
            .to_string(scope)
            .map(|encoding| encoding.to_rust_string_lossy(scope));
    }
    let options = value.to_object(scope)?;
    let key = v8::String::new(scope, "encoding")?;
    options
        .get(scope, key.into())?
        .to_string(scope)
        .map(|encoding| encoding.to_rust_string_lossy(scope))
}

fn throw_error(scope: &mut v8::PinScope, message: &str) {
    if let Some(message) = v8::String::new(scope, message) {
        scope.throw_exception(v8::Exception::error(scope, message));
    }
}
