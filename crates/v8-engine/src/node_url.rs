//! URL parsing and file URL conversions exposed through the initial `node:url` surface.

use engine_core::runtime::RuntimeError;

/// Installs the internal URL dispatcher used by builtin module shims.
pub(super) fn install(
    scope: &mut v8::PinScope,
    global: v8::Local<v8::Object>,
) -> Result<(), RuntimeError> {
    let function = v8::Function::builder(url_callback)
        .build(scope)
        .ok_or_else(|| RuntimeError::Engine("could not create node:url adapter".to_owned()))?;
    let name = v8::String::new(scope, "__pneUrl")
        .ok_or_else(|| RuntimeError::Engine("could not allocate node:url name".to_owned()))?;
    if global
        .set(scope, name.into(), function.into())
        .unwrap_or(false)
    {
        Ok(())
    } else {
        Err(RuntimeError::Engine(
            "could not install node:url adapter".to_owned(),
        ))
    }
}

/// Builds the CommonJS exports object for `require("url")`.
pub(super) fn create_commonjs_exports<'s>(
    scope: &mut v8::PinScope<'s, '_>,
) -> Result<v8::Local<'s, v8::Object>, String> {
    let exports = v8::Object::new(scope);
    for operation in operations() {
        let data = v8::String::new(scope, operation)
            .ok_or_else(|| "could not allocate node:url method name".to_owned())?;
        let function = v8::Function::builder(url_callback)
            .data(data.into())
            .build(scope)
            .ok_or_else(|| format!("could not create url.{operation}"))?;
        let property = v8::String::new(scope, operation)
            .ok_or_else(|| "could not allocate node:url property name".to_owned())?;
        if !exports
            .set(scope, property.into(), function.into())
            .unwrap_or(false)
        {
            return Err(format!("could not install url.{operation}"));
        }
    }
    Ok(exports)
}

fn operations() -> [&'static str; 3] {
    ["parse", "fileURLToPath", "pathToFileURL"]
}

#[allow(clippy::needless_pass_by_value)]
fn url_callback(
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
            throw_error(scope, "node:url operation is missing");
            return;
        };
        (operation, 0)
    } else {
        let Some(operation) = arguments
            .get(0)
            .to_string(scope)
            .map(|value| value.to_rust_string_lossy(scope))
        else {
            throw_error(scope, "node:url operation is missing");
            return;
        };
        (operation, 1)
    };
    let Some(input) = argument_string(scope, &arguments, offset) else {
        throw_error(scope, "node:url expects a string input");
        return;
    };
    match operation.as_str() {
        "parse" => {
            let base = if arguments.length() > offset + 1 {
                argument_string(scope, &arguments, offset + 1)
            } else {
                None
            };
            match node_compat::url::parse(&input, base.as_deref()) {
                Ok(url) => {
                    let object = v8::Object::new(scope);
                    let protocol = format!("{}:", url.scheme());
                    let search = url
                        .query()
                        .map_or_else(String::new, |value| format!("?{value}"));
                    let hash = url
                        .fragment()
                        .map_or_else(String::new, |value| format!("#{value}"));
                    let hostname = url.host_str().unwrap_or_default();
                    let port = url
                        .port()
                        .map_or_else(String::new, |value| value.to_string());
                    let host = if port.is_empty() {
                        hostname.to_owned()
                    } else {
                        format!("{hostname}:{port}")
                    };
                    let fields = [
                        ("href", url.as_str().to_owned()),
                        ("protocol", protocol),
                        ("username", url.username().to_owned()),
                        ("password", url.password().unwrap_or_default().to_owned()),
                        ("host", host),
                        ("hostname", hostname.to_owned()),
                        ("port", port),
                        ("pathname", url.path().to_owned()),
                        ("search", search),
                        ("hash", hash),
                        ("origin", url.origin().ascii_serialization()),
                    ];
                    for (name, value) in fields {
                        let (Some(name), Some(value)) =
                            (v8::String::new(scope, name), v8::String::new(scope, &value))
                        else {
                            throw_error(scope, "could not allocate parsed URL field");
                            return;
                        };
                        if !object
                            .set(scope, name.into(), value.into())
                            .unwrap_or(false)
                        {
                            throw_error(scope, "could not set parsed URL field");
                            return;
                        }
                    }
                    result.set(object.into());
                }
                Err(error) => throw_error(scope, &error.to_string()),
            }
        }
        "fileURLToPath" => match node_compat::url::parse(&input, None)
            .map_err(|error| error.to_string())
            .and_then(|url| {
                node_compat::url::file_url_to_path(&url).map_err(|error| error.to_string())
            }) {
            Ok(path) => set_result(scope, &mut result, &path.to_string_lossy()),
            Err(error) => throw_error(scope, &error),
        },
        "pathToFileURL" => match node_compat::url::path_to_file_url(&input) {
            Ok(url) => set_result(scope, &mut result, url.as_str()),
            Err(error) => throw_error(scope, &error.to_string()),
        },
        _ => throw_error(scope, "unknown node:url operation"),
    }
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

fn set_result(scope: &mut v8::PinScope, result: &mut v8::ReturnValue, value: &str) {
    if let Some(value) = v8::String::new(scope, value) {
        result.set(value.into());
    }
}

fn throw_error(scope: &mut v8::PinScope, message: &str) {
    if let Some(message) = v8::String::new(scope, message) {
        scope.throw_exception(v8::Exception::error(scope, message));
    }
}
