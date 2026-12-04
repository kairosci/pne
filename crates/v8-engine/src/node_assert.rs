//! JavaScript assertion helpers for the Node compatibility surface.

use engine_core::runtime::RuntimeError;

const ASSERT_SOURCE: &str = r#"
(() => {
  class AssertionError extends Error {
    constructor(actual, expected, operator, message) {
      super(message || `Assertion failed: ${operator}`);
      this.name = "AssertionError";
      this.code = "ERR_ASSERTION";
      this.actual = actual;
      this.expected = expected;
      this.operator = operator;
    }
  }
  const deepEqual = (left, right, strict = true, seen = new Map()) => {
    if (Object.is(left, right)) return true;
    if (left === null || right === null || typeof left !== "object" || typeof right !== "object") return !strict && left == right;
    if (strict && Object.getPrototypeOf(left) !== Object.getPrototypeOf(right)) return false;
    let rights = seen.get(left);
    if (rights && rights.has(right)) return true;
    if (!rights) { rights = new Set(); seen.set(left, rights); }
    rights.add(right);
    if (left instanceof Date) return left.getTime() === right.getTime();
    if (left instanceof RegExp) return left.source === right.source && left.flags === right.flags;
    if (left instanceof Error && (left.name !== right.name || left.message !== right.message)) return false;
    if (left instanceof ArrayBuffer) {
      if (left.byteLength !== right.byteLength) return false;
      const a = new Uint8Array(left), b = new Uint8Array(right);
      return a.every((value, index) => value === b[index]);
    }
    if (ArrayBuffer.isView(left)) {
      if (left.constructor !== right.constructor || left.byteLength !== right.byteLength) return false;
      if (left instanceof DataView) {
        const a = new Uint8Array(left.buffer, left.byteOffset, left.byteLength);
        const b = new Uint8Array(right.buffer, right.byteOffset, right.byteLength);
        return a.every((value, index) => value === b[index]);
      }
      if (left.length !== right.length) return false;
      for (let index = 0; index < left.length; index++) if (!Object.is(left[index], right[index])) return false;
      return true;
    }
    if (left instanceof Map || left instanceof Set) {
      if (left.size !== right.size) return false;
      const unmatched = [...right];
      for (const value of left) {
        let matched = -1;
        for (let index = 0; index < unmatched.length; index++) {
          const branch = new Map([...seen].map(([object, pairs]) => [object, new Set(pairs)]));
          if (deepEqual(value, unmatched[index], strict, branch)) { matched = index; break; }
        }
        if (matched < 0) return false;
        unmatched.splice(matched, 1);
      }
      return true;
    }
    const leftKeys = Reflect.ownKeys(left).filter(key => Object.prototype.propertyIsEnumerable.call(left, key));
    const rightKeys = Reflect.ownKeys(right).filter(key => Object.prototype.propertyIsEnumerable.call(right, key));
    if (leftKeys.length !== rightKeys.length) return false;
    return leftKeys.every(key => Object.prototype.hasOwnProperty.call(right, key) && deepEqual(left[key], right[key], strict, seen));
  };
  const matches = (error, expected) => {
    if (expected === undefined) return true;
    if (expected instanceof RegExp) return new RegExp(expected.source, expected.flags.replace(/[gy]/g, "")).test(String(error));
    if (typeof expected === "function") {
      try { if (error instanceof expected) return true; } catch {}
      try { return expected(error) === true; } catch { return false; }
    }
    if (expected && typeof expected === "object") {
      return Reflect.ownKeys(expected).every(key => deepEqual(error && error[key], expected[key], true));
    }
    return false;
  };
  const makeAssert = strict => {
    const assert = (value, message) => { if (!value) throw new AssertionError(value, true, strict ? "===" : "==", message); };
    assert.ok = assert;
    assert.fail = (actual, expected, message, operator = "fail") => { throw new AssertionError(actual, expected, operator, message); };
    assert.equal = (actual, expected, message) => {
      if (strict ? !Object.is(actual, expected) : actual != expected) throw new AssertionError(actual, expected, strict ? "strictEqual" : "==", message);
    };
    assert.notEqual = (actual, expected, message) => {
      if (strict ? Object.is(actual, expected) : actual == expected) throw new AssertionError(actual, expected, strict ? "notStrictEqual" : "!=", message);
    };
    assert.strictEqual = (actual, expected, message) => {
      if (!Object.is(actual, expected)) throw new AssertionError(actual, expected, "strictEqual", message);
    };
    assert.notStrictEqual = (actual, expected, message) => {
      if (Object.is(actual, expected)) throw new AssertionError(actual, expected, "notStrictEqual", message);
    };
    assert.deepEqual = (actual, expected, message) => {
      if (!deepEqual(actual, expected, strict)) throw new AssertionError(actual, expected, strict ? "deepStrictEqual" : "deepEqual", message);
    };
    assert.deepStrictEqual = (actual, expected, message) => {
      if (!deepEqual(actual, expected)) throw new AssertionError(actual, expected, "deepStrictEqual", message);
    };
    assert.notDeepEqual = (actual, expected, message) => {
      if (deepEqual(actual, expected, strict)) throw new AssertionError(actual, expected, "notDeepEqual", message);
    };
    assert.notDeepStrictEqual = (actual, expected, message) => {
      if (deepEqual(actual, expected)) throw new AssertionError(actual, expected, "notDeepStrictEqual", message);
    };
    assert.throws = (block, expected, message) => {
      if (typeof expected === "string" && message === undefined) { message = expected; expected = undefined; }
      let thrown;
      try { block(); } catch (error) { thrown = error; }
      if (!thrown || !matches(thrown, expected)) {
        throw new AssertionError(thrown, expected, "throws", message);
      }
      return thrown;
    };
    assert.doesNotThrow = (block, message) => {
      try { block(); } catch (error) { throw new AssertionError(error, undefined, "doesNotThrow", message); }
    };
    assert.ifError = value => { if (value) throw value; };
    assert.rejects = async (input, expected, message) => {
      if (typeof expected === "string" && message === undefined) { message = expected; expected = undefined; }
      let thrown;
      try { await (typeof input === "function" ? input() : input); } catch (error) { thrown = error; }
      if (!thrown || !matches(thrown, expected)) {
        throw new AssertionError(thrown, expected, "rejects", message);
      }
      return thrown;
    };
    assert.doesNotReject = async (input, message) => {
      try { await (typeof input === "function" ? input() : input); }
      catch (error) { throw new AssertionError(error, undefined, "doesNotReject", message); }
    };
    assert.AssertionError = AssertionError;
    assert.strict = strict ? assert : undefined;
    return assert;
  };
  const assert = makeAssert(false);
  const strict = makeAssert(true);
  assert.strict = strict;
  return { assert, strict, AssertionError };
})()
"#;

/// Installs the shared assertion API.
pub(super) fn install(
    scope: &mut v8::PinScope,
    global: v8::Local<v8::Object>,
) -> Result<(), RuntimeError> {
    let source = v8::String::new(scope, ASSERT_SOURCE)
        .ok_or_else(|| RuntimeError::Engine("could not allocate node:assert source".to_owned()))?;
    let script = v8::Script::compile(scope, source, None)
        .ok_or_else(|| RuntimeError::Engine("could not compile node:assert source".to_owned()))?;
    let api = script
        .run(scope)
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| RuntimeError::Engine("could not initialize node:assert".to_owned()))?;
    let name = v8::String::new(scope, "__pneAssert")
        .ok_or_else(|| RuntimeError::Engine("could not allocate assert API name".to_owned()))?;
    if global.set(scope, name.into(), api.into()).unwrap_or(false) {
        Ok(())
    } else {
        Err(RuntimeError::Engine(
            "could not install node:assert".to_owned(),
        ))
    }
}

/// Returns the callable CommonJS assertion export, or its strict variant.
pub(super) fn commonjs_exports<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    strict: bool,
) -> Result<v8::Local<'s, v8::Value>, String> {
    let global = scope.get_current_context().global(scope);
    let api_name = v8::String::new(scope, "__pneAssert")
        .ok_or_else(|| "could not allocate assert API name".to_owned())?;
    let api = global
        .get(scope, api_name.into())
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| "assert API is unavailable".to_owned())?;
    let key = v8::String::new(scope, if strict { "strict" } else { "assert" })
        .ok_or_else(|| "could not allocate assert export name".to_owned())?;
    api.get(scope, key.into())
        .ok_or_else(|| "assert export is missing".to_owned())
}
