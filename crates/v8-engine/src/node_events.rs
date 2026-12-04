//! JavaScript event emitter compatibility layer.

use engine_core::runtime::RuntimeError;

const EVENTS_SOURCE: &str = r#"
(() => {
  const errorMonitor = Symbol.for("events.errorMonitor");
  class EventEmitter {
    static defaultMaxListeners = 10;
    #events = new Map();
    #maxListeners;
    constructor() {
      this.#maxListeners = EventEmitter.defaultMaxListeners;
    }
    #add(type, listener, once, prepend) {
      if (typeof listener !== "function") throw new TypeError("listener must be a function");
      const listeners = this.#events.get(type) || [];
      const entry = { listener, once };
      if (prepend) listeners.unshift(entry); else listeners.push(entry);
      this.#events.set(type, listeners);
      return this;
    }
    addListener(type, listener) { return this.#add(type, listener, false, false); }
    on(type, listener) { return this.addListener(type, listener); }
    once(type, listener) { return this.#add(type, listener, true, false); }
    prependListener(type, listener) { return this.#add(type, listener, false, true); }
    prependOnceListener(type, listener) { return this.#add(type, listener, true, true); }
    emit(type, ...args) {
      const listeners = this.#events.get(type);
      if ((!listeners || listeners.length === 0) && type === "error") {
        const error = args[0];
        throw error instanceof Error ? error : new Error(error === undefined ? "Unhandled error event" : String(error));
      }
      const monitored = this.#events.get(errorMonitor);
      if (type === "error" && monitored) for (const entry of [...monitored]) entry.listener.apply(this, args);
      if (!listeners || listeners.length === 0) return false;
      for (const entry of [...listeners]) {
        if (entry.once) this.removeListener(type, entry.listener);
        entry.listener.apply(this, args);
      }
      return true;
    }
    removeListener(type, listener) {
      const listeners = this.#events.get(type);
      if (!listeners) return this;
      let index = -1;
      for (let cursor = listeners.length - 1; cursor >= 0; cursor--) {
        if (listeners[cursor].listener === listener) { index = cursor; break; }
      }
      if (index >= 0) listeners.splice(index, 1);
      if (!listeners.length) this.#events.delete(type);
      return this;
    }
    off(type, listener) { return this.removeListener(type, listener); }
    removeAllListeners(type) {
      if (arguments.length === 0) this.#events.clear(); else this.#events.delete(type);
      return this;
    }
    listeners(type) { return (this.#events.get(type) || []).map(entry => entry.listener); }
    rawListeners(type) { return this.listeners(type); }
    listenerCount(type, listener) {
      const listeners = this.#events.get(type) || [];
      return listener ? listeners.filter(entry => entry.listener === listener).length : listeners.length;
    }
    eventNames() { return [...this.#events.keys()]; }
    setMaxListeners(count) {
      if (!Number.isInteger(count) || count < 0) throw new RangeError("max listeners must be a non-negative integer");
      this.#maxListeners = count;
      return this;
    }
    getMaxListeners() { return this.#maxListeners; }
  }
  const once = (emitter, type) => new Promise((resolve, reject) => {
    const cleanup = () => { emitter.removeListener(type, onEvent); emitter.removeListener("error", onError); };
    const onEvent = (...args) => { cleanup(); resolve(args); };
    const onError = error => { cleanup(); reject(error); };
    emitter.once(type, onEvent);
    if (type !== "error") emitter.once("error", onError);
  });
  const on = (emitter, type, options = {}) => {
    const queue = [];
    const pending = [];
    let ended = false;
    let failure;
    const signal = options && options.signal;
    const highWaterMark = options && options.highWaterMark !== undefined
      ? options.highWaterMark : Number.MAX_SAFE_INTEGER;
    const lowWaterMark = options && options.lowWaterMark !== undefined
      ? options.lowWaterMark : Math.floor(highWaterMark / 2);
    if (!Number.isInteger(highWaterMark) || highWaterMark < 0 ||
        !Number.isInteger(lowWaterMark) || lowWaterMark < 0 || lowWaterMark > highWaterMark) {
      throw new RangeError("invalid event iterator watermarks");
    }
    let paused = false;
    const pauseIfNeeded = () => {
      if (!paused && queue.length >= highWaterMark && typeof emitter.pause === "function") {
        paused = true;
        emitter.pause();
      }
    };
    const resumeIfNeeded = () => {
      if (paused && queue.length <= lowWaterMark && typeof emitter.resume === "function") {
        paused = false;
        emitter.resume();
      }
    };
    const finish = error => {
      if (ended) return;
      ended = true;
      failure = error;
      emitter.removeListener(type, onEvent);
      if (type !== "error") emitter.removeListener("error", onError);
      if (options && options.close) for (const closeEvent of options.close) emitter.removeListener(closeEvent, onClose);
      if (signal) signal.removeEventListener("abort", onAbort);
      if (paused && typeof emitter.resume === "function") { paused = false; emitter.resume(); }
      while (pending.length) {
        const waiter = pending.shift();
        if (error) waiter.reject(error); else waiter.resolve({ value: undefined, done: true });
      }
    };
    const onEvent = (...args) => {
      if (pending.length) pending.shift().resolve({ value: args, done: false });
      else { queue.push(args); pauseIfNeeded(); }
    };
    const onError = error => finish(error instanceof Error ? error : new Error(String(error)));
    const onClose = () => finish();
    const onAbort = () => {
      const error = new Error("The operation was aborted");
      error.name = "AbortError";
      error.code = "ABORT_ERR";
      finish(error);
    };
    if (signal && signal.aborted) onAbort();
    else {
      emitter.on(type, onEvent);
      if (type !== "error") emitter.on("error", onError);
      if (options && options.close) for (const closeEvent of options.close) emitter.on(closeEvent, onClose);
      if (signal) signal.addEventListener("abort", onAbort, { once: true });
    }
    return {
      [Symbol.asyncIterator]() { return this; },
      next() {
        if (queue.length) {
          const value = queue.shift();
          resumeIfNeeded();
          return Promise.resolve({ value, done: false });
        }
        if (failure) { const error = failure; failure = undefined; return Promise.reject(error); }
        if (ended) return Promise.resolve({ value: undefined, done: true });
        return new Promise((resolve, reject) => pending.push({ resolve, reject }));
      },
      return() { finish(); return Promise.resolve({ value: undefined, done: true }); },
      throw(error) { finish(error); return Promise.reject(error); }
    };
  };
  const getEventListeners = (emitter, type) => emitter.listeners(type);
  const getMaxListeners = emitter => emitter.getMaxListeners();
  const setMaxListeners = (count, ...emitters) => {
    if (!Number.isInteger(count) || count < 0) throw new RangeError("max listeners must be a non-negative integer");
    if (emitters.length === 0) EventEmitter.defaultMaxListeners = count;
    else for (const emitter of emitters) emitter.setMaxListeners(count);
  };
  EventEmitter.errorMonitor = errorMonitor;
  EventEmitter.once = once;
  EventEmitter.on = on;
  return { EventEmitter, once, on, getEventListeners, getMaxListeners, setMaxListeners, errorMonitor };
})()
"#;

/// Installs the shared `events` compatibility API.
pub(super) fn install(
    scope: &mut v8::PinScope,
    global: v8::Local<v8::Object>,
) -> Result<(), RuntimeError> {
    let source = v8::String::new(scope, EVENTS_SOURCE)
        .ok_or_else(|| RuntimeError::Engine("could not allocate node:events source".to_owned()))?;
    let script = v8::Script::compile(scope, source, None)
        .ok_or_else(|| RuntimeError::Engine("could not compile node:events source".to_owned()))?;
    let api = script
        .run(scope)
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| RuntimeError::Engine("could not initialize node:events".to_owned()))?;
    let name = v8::String::new(scope, "__pneEvents").ok_or_else(|| {
        RuntimeError::Engine("could not allocate node:events API name".to_owned())
    })?;
    if global.set(scope, name.into(), api.into()).unwrap_or(false) {
        Ok(())
    } else {
        Err(RuntimeError::Engine(
            "could not install node:events".to_owned(),
        ))
    }
}

/// Returns the shared JavaScript API object.
pub(super) fn api<'s>(
    scope: &mut v8::PinScope<'s, '_>,
) -> Result<v8::Local<'s, v8::Object>, String> {
    let global = scope.get_current_context().global(scope);
    let name = v8::String::new(scope, "__pneEvents")
        .ok_or_else(|| "could not allocate events API name".to_owned())?;
    global
        .get(scope, name.into())
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| "events API is unavailable".to_owned())
}

/// Returns the CommonJS default export (the EventEmitter constructor).
pub(super) fn commonjs_exports<'s>(
    scope: &mut v8::PinScope<'s, '_>,
) -> Result<v8::Local<'s, v8::Value>, String> {
    let api = api(scope)?;
    let name = v8::String::new(scope, "EventEmitter")
        .ok_or_else(|| "could not allocate EventEmitter name".to_owned())?;
    let emitter = api
        .get(scope, name.into())
        .ok_or_else(|| "EventEmitter export is missing".to_owned())?;
    let Ok(emitter_function) = v8::Local::<v8::Function>::try_from(emitter) else {
        return Err("EventEmitter export is not a constructor".to_owned());
    };
    let names = [
        "EventEmitter",
        "once",
        "on",
        "getEventListeners",
        "getMaxListeners",
        "setMaxListeners",
        "errorMonitor",
    ];
    for property in names {
        let key = v8::String::new(scope, property)
            .ok_or_else(|| "could not allocate events property".to_owned())?;
        let value = api
            .get(scope, key.into())
            .ok_or_else(|| format!("events.{property} is missing"))?;
        if !emitter_function
            .set(scope, key.into(), value)
            .unwrap_or(false)
        {
            return Err(format!("could not install events.{property}"));
        }
    }
    Ok(emitter_function.into())
}
