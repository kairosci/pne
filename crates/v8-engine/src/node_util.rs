//! JavaScript utility helpers for the Node compatibility surface.

use engine_core::runtime::RuntimeError;

const UTIL_SOURCE: &str = r#"
(() => {
  const promisifyCustom = Symbol.for("nodejs.util.promisify.custom");
  const inspect = (value, options = {}) => {
    if (typeof value === "string") return `'${value.replaceAll("'", "\\'")}'`;
    if (typeof value === "bigint") return `${value}n`;
    if (typeof value === "function") return `[Function${value.name ? `: ${value.name}` : ""}]`;
    try {
      const seen = new WeakSet();
      return JSON.stringify(value, (key, item) => {
        if (item && typeof item === "object") {
          if (seen.has(item)) return "[Circular]";
          seen.add(item);
        }
        return item;
      }, options && options.compact === false ? 2 : undefined) ?? String(value);
    } catch { return String(value); }
  };
  const promisify = original => {
    if (typeof original !== "function") throw new TypeError("promisify expects a function");
    if (original[promisifyCustom]) return original[promisifyCustom];
    return function(...args) {
      return new Promise((resolve, reject) => {
        original.call(this, ...args, (error, value) => error ? reject(error) : resolve(value));
      });
    };
  };
  promisify.custom = promisifyCustom;
  const callbackify = original => {
    if (typeof original !== "function") throw new TypeError("callbackify expects a function");
    return function(...args) {
      const callback = args.pop();
      if (typeof callback !== "function") throw new TypeError("callback must be a function");
      let promise;
      try { promise = Promise.resolve(original.apply(this, args)); }
      catch (error) { promise = Promise.reject(error); }
      promise.then(value => process.nextTick(callback, null, value), error => {
        const reason = error === null || error === undefined ? new Error("Promise was rejected with a falsy value") : error;
        process.nextTick(callback, reason);
      });
    };
  };
  const format = (template, ...args) => {
    if (typeof template !== "string") return [template, ...args].map(value => typeof value === "string" ? value : inspect(value)).join(" ");
    let index = 0;
    const output = template.replace(/%[sdifjoOc%]/g, token => {
      if (token === "%%") return "%";
      if (index >= args.length) return token;
      const value = args[index++];
      switch (token) {
        case "%s": return String(value);
        case "%d": return String(Number(value));
        case "%i": return String(Number.parseInt(value, 10));
        case "%f": return String(Number.parseFloat(value));
        case "%j": try { return JSON.stringify(value); } catch { return "[Circular]"; }
        case "%o": case "%O": return inspect(value);
        case "%c": return "";
        default: return token;
      }
    });
    return output + (index < args.length ? ` ${args.slice(index).map(value => typeof value === "string" ? value : inspect(value)).join(" ")}` : "");
  };
  const formatWithOptions = (options, template, ...args) => format(template, ...args);
  const isDeepStrictEqual = (left, right) => {
    try { globalThis.__pneAssert.assert.deepStrictEqual(left, right); return true; }
    catch { return false; }
  };
  const inherits = (constructor, superConstructor) => {
    if (typeof constructor !== "function" || typeof superConstructor !== "function") {
      throw new TypeError("inherits expects constructor functions");
    }
    constructor.super_ = superConstructor;
    Object.setPrototypeOf(constructor.prototype, superConstructor.prototype);
  };
  const toUSVString = value => {
    const input = String(value);
    let output = "";
    for (let index = 0; index < input.length; index++) {
      const code = input.charCodeAt(index);
      if (code >= 0xD800 && code <= 0xDBFF) {
        const next = input.charCodeAt(index + 1);
        if (next >= 0xDC00 && next <= 0xDFFF) output += input[index] + input[++index];
        else output += "\uFFFD";
      } else if (code >= 0xDC00 && code <= 0xDFFF) output += "\uFFFD";
      else output += input[index];
    }
    return output;
  };
  const stripVTControlCharacters = value => String(value).replace(/\x1B(?:\[[0-?]*[ -/]*[@-~]|\][^\x07]*(?:\x07|\x1B\\))|\u009B[0-?]*[ -/]*[@-~]/g, "");
  inspect.custom = Symbol.for("nodejs.util.inspect.custom");
  const types = {
    isArgumentsObject: value => Object.prototype.toString.call(value) === "[object Arguments]",
    isAnyArrayBuffer: value => value instanceof ArrayBuffer || (typeof SharedArrayBuffer !== "undefined" && value instanceof SharedArrayBuffer),
    isArrayBuffer: value => value instanceof ArrayBuffer,
    isArrayBufferView: value => ArrayBuffer.isView(value),
    isAsyncFunction: value => Object.prototype.toString.call(value) === "[object AsyncFunction]",
    isDate: value => value instanceof Date,
    isDataView: value => value instanceof DataView,
    isFloat32Array: value => value instanceof Float32Array,
    isFloat64Array: value => value instanceof Float64Array,
    isGeneratorFunction: value => Object.prototype.toString.call(value) === "[object GeneratorFunction]",
    isMap: value => value instanceof Map,
    isNativeError: value => value instanceof Error,
    isPromise: value => value instanceof Promise,
    isRegExp: value => value instanceof RegExp,
    isSet: value => value instanceof Set,
    isTypedArray: value => ArrayBuffer.isView(value) && !(value instanceof DataView),
    isUint8Array: value => value instanceof Uint8Array,
    isWeakMap: value => value instanceof WeakMap,
    isWeakSet: value => value instanceof WeakSet
  };
  return { promisify, callbackify, format, formatWithOptions, inspect, inherits,
    isDeepStrictEqual, stripVTControlCharacters, toUSVString, types };
})()
"#;

/// Installs the shared `util` compatibility API.
pub(super) fn install(
    scope: &mut v8::PinScope,
    global: v8::Local<v8::Object>,
) -> Result<(), RuntimeError> {
    let source = v8::String::new(scope, UTIL_SOURCE)
        .ok_or_else(|| RuntimeError::Engine("could not allocate node:util source".to_owned()))?;
    let script = v8::Script::compile(scope, source, None)
        .ok_or_else(|| RuntimeError::Engine("could not compile node:util source".to_owned()))?;
    let api = script
        .run(scope)
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| RuntimeError::Engine("could not initialize node:util".to_owned()))?;
    let name = v8::String::new(scope, "__pneUtil")
        .ok_or_else(|| RuntimeError::Engine("could not allocate util API name".to_owned()))?;
    if global.set(scope, name.into(), api.into()).unwrap_or(false) {
        Ok(())
    } else {
        Err(RuntimeError::Engine(
            "could not install node:util".to_owned(),
        ))
    }
}

/// Returns the shared util API object.
pub(super) fn api<'s>(
    scope: &mut v8::PinScope<'s, '_>,
) -> Result<v8::Local<'s, v8::Object>, String> {
    let global = scope.get_current_context().global(scope);
    let name = v8::String::new(scope, "__pneUtil")
        .ok_or_else(|| "could not allocate util API name".to_owned())?;
    global
        .get(scope, name.into())
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| "util API is unavailable".to_owned())
}

/// Returns CommonJS exports for `util`.
pub(super) fn commonjs_exports<'s>(
    scope: &mut v8::PinScope<'s, '_>,
) -> Result<v8::Local<'s, v8::Object>, String> {
    api(scope)
}
