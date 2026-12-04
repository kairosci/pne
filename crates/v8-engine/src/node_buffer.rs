//! Initial Buffer implementation backed by V8 typed arrays.

use base64::Engine as _;
use engine_core::runtime::RuntimeError;

const API_SOURCE: &str = r#"
(() => {
  const native = globalThis.__pneBufferNative;
  function Buffer(value, encoding) { return Buffer.from(value, encoding); }
  Buffer.prototype = Object.create(Uint8Array.prototype);
  Object.defineProperty(Buffer.prototype, "constructor", { value: Buffer });
  Buffer.from = (value, encoding = "utf8") => {
    const result = native("from", value, encoding);
    Object.setPrototypeOf(result, Buffer.prototype);
    return result;
  };
  Buffer.alloc = size => {
    const result = native("alloc", size);
    Object.setPrototypeOf(result, Buffer.prototype);
    return result;
  };
  Buffer.allocUnsafe = Buffer.alloc;
  Buffer.isBuffer = value => value instanceof Buffer;
  Buffer.byteLength = (value, encoding = "utf8") => native("byteLength", value, encoding);
  Buffer.isEncoding = encoding => native("isEncoding", encoding);
  Buffer.prototype.toString = function(encoding = "utf8", start = 0, end = this.length) {
    return native("toString", this, encoding, start, end);
  };
  return Buffer;
})()
"#;

/// Installs the Buffer global and its native conversion callback.
pub(super) fn install(
    scope: &mut v8::PinScope,
    global: v8::Local<v8::Object>,
) -> Result<(), RuntimeError> {
    let callback = v8::Function::builder(buffer_callback)
        .build(scope)
        .ok_or_else(|| RuntimeError::Engine("could not create Buffer adapter".to_owned()))?;
    set_global(scope, global, "__pneBufferNative", callback.into())?;
    let source = v8::String::new(scope, API_SOURCE)
        .ok_or_else(|| RuntimeError::Engine("could not allocate Buffer source".to_owned()))?;
    let script = v8::Script::compile(scope, source, None)
        .ok_or_else(|| RuntimeError::Engine("could not compile Buffer facade".to_owned()))?;
    let buffer = script
        .run(scope)
        .ok_or_else(|| RuntimeError::Engine("could not initialize Buffer facade".to_owned()))?;
    set_global(scope, global, "Buffer", buffer)
}

/// Returns CommonJS exports for `node:buffer`.
pub(super) fn commonjs_exports<'s>(
    scope: &mut v8::PinScope<'s, '_>,
) -> Result<v8::Local<'s, v8::Object>, String> {
    let global = scope.get_current_context().global(scope);
    let key = v8::String::new(scope, "Buffer")
        .ok_or_else(|| "could not allocate Buffer name".to_owned())?;
    let buffer = global
        .get(scope, key.into())
        .ok_or_else(|| "Buffer global is unavailable".to_owned())?;
    let exports = v8::Object::new(scope);
    let key = v8::String::new(scope, "Buffer")
        .ok_or_else(|| "could not allocate export name".to_owned())?;
    if !exports.set(scope, key.into(), buffer).unwrap_or(false) {
        return Err("could not install Buffer export".to_owned());
    }
    for name in [
        "isBuffer",
        "byteLength",
        "isEncoding",
        "from",
        "alloc",
        "allocUnsafe",
    ] {
        let key = v8::String::new(scope, name)
            .ok_or_else(|| "could not allocate Buffer method name".to_owned())?;
        let value = buffer
            .to_object(scope)
            .and_then(|object| object.get(scope, key.into()))
            .ok_or_else(|| format!("Buffer.{name} is unavailable"))?;
        let key = v8::String::new(scope, name)
            .ok_or_else(|| "could not allocate export name".to_owned())?;
        if !exports.set(scope, key.into(), value).unwrap_or(false) {
            return Err(format!("could not install Buffer.{name} export"));
        }
    }
    let constants = v8::Object::new(scope);
    for (name, value) in [
        ("MAX_LENGTH", 16_777_216),
        ("MAX_STRING_LENGTH", 16_777_216),
    ] {
        let key = v8::String::new(scope, name)
            .ok_or_else(|| "could not allocate Buffer constant name".to_owned())?;
        if !constants
            .set(
                scope,
                key.into(),
                v8::Integer::new_from_unsigned(scope, value).into(),
            )
            .unwrap_or(false)
        {
            return Err("could not install Buffer constant".to_owned());
        }
    }
    let key = v8::String::new(scope, "constants")
        .ok_or_else(|| "could not allocate Buffer constants export".to_owned())?;
    if !exports
        .set(scope, key.into(), constants.into())
        .unwrap_or(false)
    {
        return Err("could not install Buffer constants".to_owned());
    }
    Ok(exports)
}

#[allow(clippy::needless_pass_by_value)]
fn buffer_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    let Some(operation) = string_arg(scope, &arguments, 0) else {
        throw_error(scope, "Buffer operation is missing");
        return;
    };
    match operation.as_str() {
        "alloc" => {
            let size = arguments.get(1);
            if !size.is_uint32() || size.uint32_value(scope).unwrap_or(u32::MAX) > 16 * 1024 * 1024
            {
                throw_error(scope, "Buffer size must be an integer from 0 to 16777216");
                return;
            }
            result.set(make_uint8_array(
                scope,
                vec![0; size.uint32_value(scope).unwrap_or(0) as usize],
            ));
        }
        "from" => {
            let input = arguments.get(1);
            let bytes = if input.is_string() {
                let Some(text) = input
                    .to_string(scope)
                    .map(|s| s.to_rust_string_lossy(scope))
                else {
                    throw_error(scope, "could not read Buffer input");
                    return;
                };
                let encoding =
                    string_arg(scope, &arguments, 2).unwrap_or_else(|| "utf8".to_owned());
                match decode(&text, &encoding) {
                    Some(bytes) => bytes,
                    None => {
                        throw_error(scope, "invalid Buffer encoding or input");
                        return;
                    }
                }
            } else if let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(input) {
                let mut bytes = vec![0; view.byte_length()];
                view.copy_contents(&mut bytes);
                bytes
            } else {
                throw_error(scope, "Buffer.from expects a string or typed array");
                return;
            };
            result.set(make_uint8_array(scope, bytes));
        }
        "byteLength" => {
            let input = arguments.get(1);
            let length = if input.is_string() {
                let text = input
                    .to_string(scope)
                    .map(|s| s.to_rust_string_lossy(scope))
                    .unwrap_or_default();
                let encoding =
                    string_arg(scope, &arguments, 2).unwrap_or_else(|| "utf8".to_owned());
                match decode(&text, &encoding) {
                    Some(bytes) => bytes.len(),
                    None => {
                        throw_error(scope, "unsupported Buffer encoding");
                        return;
                    }
                }
            } else if let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(input) {
                view.byte_length()
            } else {
                throw_error(scope, "Buffer.byteLength expects a string or typed array");
                return;
            };
            result.set(v8::Integer::new_from_unsigned(scope, length as u32).into());
        }
        "isEncoding" => {
            let supported = string_arg(scope, &arguments, 1)
                .is_some_and(|encoding| encoding_supported(&encoding));
            result.set(v8::Boolean::new(scope, supported).into());
        }
        "toString" => {
            let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(arguments.get(1)) else {
                throw_error(scope, "Buffer.toString receiver must be a Buffer");
                return;
            };
            let mut bytes = vec![0; view.byte_length()];
            view.copy_contents(&mut bytes);
            let start = arguments.get(3).uint32_value(scope).unwrap_or(0) as usize;
            let end = arguments
                .get(4)
                .uint32_value(scope)
                .unwrap_or(bytes.len() as u32) as usize;
            let slice =
                &bytes[start.min(bytes.len())..end.min(bytes.len()).max(start.min(bytes.len()))];
            let encoding = string_arg(scope, &arguments, 2).unwrap_or_else(|| "utf8".to_owned());
            let Some(text) = encode(slice, &encoding) else {
                throw_error(scope, "unsupported Buffer encoding");
                return;
            };
            if let Some(text) = v8::String::new(scope, &text) {
                result.set(text.into());
            }
        }
        _ => throw_error(scope, "unknown Buffer operation"),
    }
}

fn make_uint8_array<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    bytes: Vec<u8>,
) -> v8::Local<'s, v8::Value> {
    let length = bytes.len();
    let backing = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
    let buffer = v8::ArrayBuffer::with_backing_store(scope, &backing);
    v8::Uint8Array::new(scope, buffer, 0, length)
        .map_or_else(|| v8::undefined(scope).into(), Into::into)
}

pub(super) fn from_bytes<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    bytes: Vec<u8>,
) -> Option<v8::Local<'s, v8::Value>> {
    let array = make_uint8_array(scope, bytes).to_object(scope)?;
    let global = scope.get_current_context().global(scope);
    let key = v8::String::new(scope, "Buffer")?;
    let constructor = global.get(scope, key.into())?.to_object(scope)?;
    let key = v8::String::new(scope, "prototype")?;
    let prototype = constructor.get(scope, key.into())?;
    array.set_prototype(scope, prototype).map(|_| array.into())
}

pub(super) fn bytes_from_value(
    scope: &mut v8::PinScope,
    value: v8::Local<v8::Value>,
    encoding: &str,
) -> Option<Vec<u8>> {
    if value.is_string() {
        let text = value.to_string(scope)?.to_rust_string_lossy(scope);
        decode(&text, encoding)
    } else if let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(value) {
        let mut bytes = vec![0; view.byte_length()];
        view.copy_contents(&mut bytes);
        Some(bytes)
    } else {
        None
    }
}

pub(super) fn encode_bytes(bytes: &[u8], encoding: &str) -> Option<String> {
    encode(bytes, encoding)
}

fn decode(value: &str, encoding: &str) -> Option<Vec<u8>> {
    match encoding.to_ascii_lowercase().as_str() {
        "utf8" | "utf-8" => Some(value.as_bytes().to_vec()),
        "hex" => hex::decode(value).ok(),
        "base64" => base64::engine::general_purpose::STANDARD.decode(value).ok(),
        "base64url" => base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(value)
            .ok(),
        _ => None,
    }
}

fn encode(bytes: &[u8], encoding: &str) -> Option<String> {
    match encoding.to_ascii_lowercase().as_str() {
        "utf8" | "utf-8" => Some(String::from_utf8_lossy(bytes).into_owned()),
        "hex" => Some(hex::encode(bytes)),
        "base64" => Some(base64::engine::general_purpose::STANDARD.encode(bytes)),
        "base64url" => Some(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)),
        _ => None,
    }
}

fn encoding_supported(encoding: &str) -> bool {
    matches!(
        encoding.to_ascii_lowercase().as_str(),
        "utf8" | "utf-8" | "hex" | "base64" | "base64url"
    )
}

fn string_arg(
    scope: &mut v8::PinScope,
    args: &v8::FunctionCallbackArguments,
    index: i32,
) -> Option<String> {
    let value = args.get(index);
    value
        .is_string()
        .then(|| {
            value
                .to_string(scope)
                .map(|s| s.to_rust_string_lossy(scope))
        })
        .flatten()
}

fn set_global(
    scope: &mut v8::PinScope,
    global: v8::Local<v8::Object>,
    name: &str,
    value: v8::Local<v8::Value>,
) -> Result<(), RuntimeError> {
    let key = v8::String::new(scope, name)
        .ok_or_else(|| RuntimeError::Engine("could not allocate Buffer property".to_owned()))?;
    if global.set(scope, key.into(), value).unwrap_or(false) {
        Ok(())
    } else {
        Err(RuntimeError::Engine(
            "could not install Buffer property".to_owned(),
        ))
    }
}

fn throw_error(scope: &mut v8::PinScope, message: &str) {
    if let Some(message) = v8::String::new(scope, message) {
        scope.throw_exception(v8::Exception::error(scope, message));
    }
}
