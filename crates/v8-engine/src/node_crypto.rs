//! Hash and HMAC helpers exposed through the initial `node:crypto` API.

use engine_core::runtime::RuntimeError;

const CRYPTO_API_SOURCE: &str = r#"
(() => {
  const native = globalThis.__pneCryptoNative;
  const Buffer = globalThis.Buffer;
  const algorithms = ["sha256", "sha384", "sha512", "blake3"];
  const makeDigest = (operation, algorithm, key) => {
    let chunks = [];
    let finalized = false;
    const hash = {
      update(data) {
        if (finalized) throw new Error("digest has already been finalized");
        if (typeof data === "string") data = Buffer.from(data);
        if (!ArrayBuffer.isView(data)) throw new TypeError("hash input must be a string or typed array");
        chunks.push(Buffer.from(data));
        return hash;
      },
      digest(encoding) {
        if (finalized) throw new Error("digest has already been finalized");
        finalized = true;
        const length = chunks.reduce((sum, chunk) => sum + chunk.length, 0);
        const input = new Uint8Array(length);
        let offset = 0;
        for (const chunk of chunks) { input.set(chunk, offset); offset += chunk.length; }
        chunks = [];
        return native(operation, algorithm, input, encoding || "buffer", key);
      }
    };
    return hash;
  };
  return {
    createHash: algorithm => makeDigest("digest", algorithm),
    createHmac: (algorithm, key) => {
      if (typeof key === "string") key = Buffer.from(key);
      if (!ArrayBuffer.isView(key)) throw new TypeError("HMAC key must be a string or typed array");
      return makeDigest("hmac", algorithm, key);
    },
    getHashes: () => algorithms.slice()
  };
})()
"#;

/// Installs the internal crypto adapter and its JavaScript streaming facade.
pub(super) fn install(
    scope: &mut v8::PinScope,
    global: v8::Local<v8::Object>,
) -> Result<(), RuntimeError> {
    let native = v8::Function::builder(crypto_callback)
        .build(scope)
        .ok_or_else(|| RuntimeError::Engine("could not create node:crypto adapter".to_owned()))?;
    set_global(scope, global, "__pneCryptoNative", native.into())?;

    let source = v8::String::new(scope, CRYPTO_API_SOURCE)
        .ok_or_else(|| RuntimeError::Engine("could not allocate node:crypto source".to_owned()))?;
    let script = v8::Script::compile(scope, source, None)
        .ok_or_else(|| RuntimeError::Engine("could not compile node:crypto facade".to_owned()))?;
    let api = script
        .run(scope)
        .and_then(|value| value.try_cast::<v8::Object>().ok())
        .ok_or_else(|| {
            RuntimeError::Engine("could not initialize node:crypto facade".to_owned())
        })?;
    set_global(scope, global, "__pneCryptoApi", api.into())
}

/// Returns the shared JavaScript API object for CommonJS exports.
pub(super) fn commonjs_exports<'s>(
    scope: &mut v8::PinScope<'s, '_>,
) -> Result<v8::Local<'s, v8::Object>, String> {
    let global = scope.get_current_context().global(scope);
    let name = v8::String::new(scope, "__pneCryptoApi")
        .ok_or_else(|| "could not allocate node:crypto API name".to_owned())?;
    global
        .get(scope, name.into())
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| "node:crypto API object is unavailable".to_owned())
}

fn set_global(
    scope: &mut v8::PinScope,
    global: v8::Local<v8::Object>,
    name: &str,
    value: v8::Local<v8::Value>,
) -> Result<(), RuntimeError> {
    let name = v8::String::new(scope, name).ok_or_else(|| {
        RuntimeError::Engine("could not allocate node:crypto property".to_owned())
    })?;
    if global.set(scope, name.into(), value).unwrap_or(false) {
        Ok(())
    } else {
        Err(RuntimeError::Engine(
            "could not install node:crypto property".to_owned(),
        ))
    }
}

#[allow(clippy::needless_pass_by_value)]
fn crypto_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    let Some(operation) = string_argument(scope, &arguments, 0) else {
        throw_error(scope, "node:crypto operation is missing");
        return;
    };
    let Some(algorithm) =
        string_argument(scope, &arguments, 1).and_then(|value| parse_algorithm(&value))
    else {
        throw_error(scope, "unsupported node:crypto digest algorithm");
        return;
    };
    let Ok(input) = v8::Local::<v8::ArrayBufferView>::try_from(arguments.get(2)) else {
        throw_error(scope, "node:crypto input must be a typed array");
        return;
    };
    let mut content = vec![0; input.byte_length()];
    input.copy_contents(&mut content);
    let Some(encoding_name) = string_argument(scope, &arguments, 3) else {
        throw_error(scope, "unsupported node:crypto digest encoding");
        return;
    };
    let output_buffer = encoding_name == "buffer";
    let Some(encoding) = parse_encoding(if output_buffer { "hex" } else { &encoding_name }) else {
        throw_error(scope, "unsupported node:crypto digest encoding");
        return;
    };
    let digest = if operation == "digest" {
        Ok(node_compat::crypto::digest(&content, algorithm, encoding))
    } else if operation == "hmac" {
        let Ok(key) = v8::Local::<v8::ArrayBufferView>::try_from(arguments.get(4)) else {
            throw_error(scope, "HMAC key must be a typed array");
            return;
        };
        let mut key_bytes = vec![0; key.byte_length()];
        key.copy_contents(&mut key_bytes);
        let Some(algorithm) =
            string_argument(scope, &arguments, 1).and_then(|value| parse_hmac_algorithm(&value))
        else {
            throw_error(scope, "unsupported node:crypto HMAC algorithm");
            return;
        };
        node_compat::crypto::hmac_digest(&key_bytes, &content, algorithm, encoding)
            .map_err(|error| error.to_string())
    } else {
        throw_error(scope, "unknown node:crypto operation");
        return;
    };
    match digest {
        Ok(digest) => {
            if output_buffer {
                match hex::decode(digest)
                    .ok()
                    .and_then(|bytes| crate::node_buffer::from_bytes(scope, bytes))
                {
                    Some(value) => result.set(value),
                    None => throw_error(scope, "could not create binary digest Buffer"),
                }
            } else if let Some(value) = v8::String::new(scope, &digest) {
                result.set(value.into());
            }
        }
        Err(error) => throw_error(scope, &error),
    }
}

fn string_argument(
    scope: &mut v8::PinScope,
    arguments: &v8::FunctionCallbackArguments,
    index: i32,
) -> Option<String> {
    let value = arguments.get(index);
    if !value.is_string() {
        return None;
    }
    value
        .to_string(scope)
        .map(|value| value.to_rust_string_lossy(scope))
}

fn parse_algorithm(value: &str) -> Option<node_compat::crypto::DigestAlgorithm> {
    match value.to_ascii_lowercase().as_str() {
        "sha256" => Some(node_compat::crypto::DigestAlgorithm::Sha256),
        "sha384" => Some(node_compat::crypto::DigestAlgorithm::Sha384),
        "sha512" => Some(node_compat::crypto::DigestAlgorithm::Sha512),
        "blake3" => Some(node_compat::crypto::DigestAlgorithm::Blake3),
        _ => None,
    }
}

fn parse_encoding(value: &str) -> Option<node_compat::crypto::DigestEncoding> {
    match value.to_ascii_lowercase().as_str() {
        "hex" => Some(node_compat::crypto::DigestEncoding::Hex),
        "base64" => Some(node_compat::crypto::DigestEncoding::Base64),
        "base64url" => Some(node_compat::crypto::DigestEncoding::Base64Url),
        _ => None,
    }
}

fn parse_hmac_algorithm(value: &str) -> Option<node_compat::crypto::HmacAlgorithm> {
    match value.to_ascii_lowercase().as_str() {
        "sha256" => Some(node_compat::crypto::HmacAlgorithm::Sha256),
        "sha384" => Some(node_compat::crypto::HmacAlgorithm::Sha384),
        "sha512" => Some(node_compat::crypto::HmacAlgorithm::Sha512),
        _ => None,
    }
}

fn throw_error(scope: &mut v8::PinScope, message: &str) {
    if let Some(message) = v8::String::new(scope, message) {
        scope.throw_exception(v8::Exception::error(scope, message));
    }
}
