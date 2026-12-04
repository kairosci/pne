//! Host timers dispatched on the isolate thread.

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use engine_core::runtime::RuntimeError;

const TIMER_API_SOURCE: &str = r#"
(() => {
  const native = globalThis.__pneTimersNative;
  const schedule = (repeat, callback, delay, args) => {
    if (typeof callback !== "function") throw new TypeError("timer callback must be a function");
    return native("schedule", () => callback(...args), delay, repeat);
  };
  const setTimeout = (callback, delay = 0, ...args) => schedule(false, callback, delay, args);
  const setInterval = (callback, delay = 1, ...args) => schedule(true, callback, delay, args);
  const clearTimeout = id => native("clear", id);
  const clearInterval = clearTimeout;
  globalThis.setTimeout = setTimeout;
  globalThis.setInterval = setInterval;
  globalThis.clearTimeout = clearTimeout;
  globalThis.clearInterval = clearInterval;
  return { setTimeout, setInterval, clearTimeout, clearInterval };
})()
"#;

const TIMER_PROMISES_SOURCE: &str = r#"
(() => {
  const { setTimeout: timeout, setInterval: interval, clearTimeout, clearInterval } = globalThis.__pneTimersApi;
  const abortError = () => {
    const error = new Error("The operation was aborted");
    error.name = "AbortError";
    error.code = "ABORT_ERR";
    return error;
  };
  const setTimeout = (delay, value, options = {}) => new Promise((resolve, reject) => {
    const signal = options && options.signal;
    if (signal && signal.aborted) { reject(abortError()); return; }
    let settled = false;
    let abort;
    const cleanup = () => { if (signal && abort) signal.removeEventListener("abort", abort); };
    const timer = timeout(() => {
      if (settled) return;
      settled = true;
      cleanup();
      resolve(value);
    }, delay);
    abort = () => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      cleanup();
      reject(abortError());
    };
    if (signal) signal.addEventListener("abort", abort, { once: true });
  });
  const setImmediate = (value, options) => setTimeout(0, value, options);
  async function* setInterval(delay, value, options = {}) {
    const signal = options && options.signal;
    const queue = [];
    let wake;
    let aborted = Boolean(signal && signal.aborted);
    const notify = () => { if (wake) { const resume = wake; wake = undefined; resume(); } };
    const timer = interval(() => { queue.push(value); notify(); }, delay);
    const onAbort = () => { aborted = true; notify(); };
    if (signal) signal.addEventListener("abort", onAbort, { once: true });
    try {
      while (!aborted) {
        while (queue.length) yield queue.shift();
        await new Promise(resolve => { wake = resolve; });
      }
      while (queue.length) yield queue.shift();
    } finally {
      clearInterval(timer);
      if (signal) signal.removeEventListener("abort", onAbort);
    }
  }
  return { setTimeout, setImmediate, setInterval };
})()
"#;

const TIMER_STATE_EMBEDDER_SLOT: i32 = 3;
const ISOLATE_EMBEDDER_SLOT: i32 = 4;
const MAX_TIMEOUT_MS: f64 = 2_147_483_647.0;

struct TimerEntry {
    callback: v8::Global<v8::Function>,
    repeats: bool,
    cancellation: Arc<(Mutex<bool>, Condvar)>,
}

struct NextTickEntry {
    callback: v8::Global<v8::Function>,
    arguments: Vec<v8::Global<v8::Value>>,
}

enum HostValue {
    Bytes(Vec<u8>),
    String(String),
    Strings(Vec<String>),
    Stats(FileStats),
    Undefined,
}

#[derive(Clone, Copy)]
pub(super) struct FileStats {
    pub size: u64,
    pub modified_ms: f64,
    pub is_file: bool,
    pub is_directory: bool,
    pub is_symlink: bool,
}

pub(super) enum IoValue {
    Bytes(Vec<u8>),
    String(String),
    Strings(Vec<String>),
    Stats(FileStats),
    Undefined,
}

enum HostMessage {
    Timer(u64),
    Complete(u64, Result<HostValue, String>),
}

#[derive(Clone, Copy)]
pub(super) enum IoResourceType {
    Callback,
    Promise,
}

impl IoResourceType {
    const fn name(self) -> &'static str {
        match self {
            Self::Callback => "FSReqCallback",
            Self::Promise => "FSReqPromise",
        }
    }
}

impl From<IoValue> for HostValue {
    fn from(value: IoValue) -> Self {
        match value {
            IoValue::Bytes(bytes) => Self::Bytes(bytes),
            IoValue::String(value) => Self::String(value),
            IoValue::Strings(values) => Self::Strings(values),
            IoValue::Stats(stats) => Self::Stats(stats),
            IoValue::Undefined => Self::Undefined,
        }
    }
}

/// Persistent timer state owned by one V8 engine instance.
pub(super) struct TimerRegistry {
    next_id: u64,
    timers: HashMap<u64, TimerEntry>,
    next_ticks: VecDeque<NextTickEntry>,
    promises: HashMap<u64, (v8::Global<v8::PromiseResolver>, IoResourceType)>,
    sender: Sender<HostMessage>,
    receiver: Receiver<HostMessage>,
}

impl TimerRegistry {
    /// Creates an empty timer registry.
    pub(super) fn new() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            next_id: 1,
            timers: HashMap::new(),
            next_ticks: VecDeque::new(),
            promises: HashMap::new(),
            sender,
            receiver,
        }
    }

    fn add(
        &mut self,
        scope: &mut v8::PinScope,
        callback: v8::Local<v8::Function>,
        delay_ms: f64,
        repeats: bool,
    ) -> Result<u64, String> {
        let id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| "timer identifier space exhausted".to_owned())?;
        let delay = if repeats {
            delay_ms.clamp(1.0, MAX_TIMEOUT_MS)
        } else {
            delay_ms.clamp(0.0, MAX_TIMEOUT_MS)
        };
        let duration = Duration::from_millis(delay as u64);
        let cancellation = Arc::new((Mutex::new(false), Condvar::new()));
        let thread_cancellation = Arc::clone(&cancellation);
        let sender = self.sender.clone();
        let timer_thread = std::thread::Builder::new()
            .name("pne-timer".to_owned())
            .spawn(move || {
                loop {
                    let (lock, condition) = &*thread_cancellation;
                    let cancelled = lock
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let (cancelled, timeout) = condition
                        .wait_timeout_while(cancelled, duration, |cancelled| !*cancelled)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if *cancelled {
                        return;
                    }
                    drop(cancelled);
                    if sender.send(HostMessage::Timer(id)).is_err()
                        || !repeats
                        || !timeout.timed_out()
                    {
                        return;
                    }
                }
            })
            .map_err(|error| format!("could not start timer worker: {error}"))?;
        drop(timer_thread);
        self.timers.insert(
            id,
            TimerEntry {
                callback: v8::Global::new(scope, callback),
                repeats,
                cancellation,
            },
        );
        Ok(id)
    }

    fn cancel(&mut self, id: u64) {
        if let Some(timer) = self.timers.remove(&id) {
            let (lock, condition) = &*timer.cancellation;
            let mut cancelled = lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *cancelled = true;
            condition.notify_all();
        }
    }

    fn next_fired(&self) -> Option<HostMessage> {
        self.receiver.recv().ok()
    }

    fn spawn_promise<'s>(
        &mut self,
        scope: &mut v8::PinScope<'s, '_>,
        resolver: v8::Local<'s, v8::PromiseResolver>,
        resource_type: IoResourceType,
        work: impl FnOnce() -> Result<IoValue, String> + Send + 'static,
    ) -> Result<v8::Local<'s, v8::Promise>, String> {
        let id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| "host task identifier space exhausted".to_owned())?;
        let promise = resolver.get_promise(scope);
        self.promises
            .insert(id, (v8::Global::new(scope, resolver), resource_type));
        let sender = self.sender.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("pne-host-io".to_owned())
            .spawn(move || {
                let _ = sender.send(HostMessage::Complete(id, work().map(Into::into)));
            })
        {
            self.promises.remove(&id);
            return Err(format!("could not start host I/O worker: {error}"));
        }
        Ok(promise)
    }

    fn callback_for<'s>(
        &mut self,
        scope: &mut v8::PinScope<'s, '_>,
        id: u64,
    ) -> Option<v8::Local<'s, v8::Function>> {
        let timer = self.timers.get(&id)?;
        let callback = v8::Local::new(scope, &timer.callback);
        if !timer.repeats {
            self.cancel(id);
        }
        Some(callback)
    }

    fn has_pending(&self) -> bool {
        !self.timers.is_empty() || !self.promises.is_empty()
    }

    fn active_resource_types(&self) -> Vec<&'static str> {
        let mut resources = Vec::with_capacity(self.timers.len() + self.promises.len());
        resources.extend(std::iter::repeat_n("Timeout", self.timers.len()));
        resources.extend(
            self.promises
                .values()
                .map(|(_, resource_type)| resource_type.name()),
        );
        resources
    }

    fn enqueue_next_tick(
        &mut self,
        scope: &mut v8::PinScope,
        callback: v8::Local<v8::Function>,
        arguments: Vec<v8::Local<v8::Value>>,
    ) {
        self.next_ticks.push_back(NextTickEntry {
            callback: v8::Global::new(scope, callback),
            arguments: arguments
                .into_iter()
                .map(|value| v8::Global::new(scope, value))
                .collect(),
        });
    }

    fn take_next_tick<'s>(
        &mut self,
        scope: &mut v8::PinScope<'s, '_>,
    ) -> Option<(v8::Local<'s, v8::Function>, Vec<v8::Local<'s, v8::Value>>)> {
        let entry = self.next_ticks.pop_front()?;
        Some((
            v8::Local::new(scope, entry.callback),
            entry
                .arguments
                .iter()
                .map(|value| v8::Local::new(scope, value))
                .collect(),
        ))
    }

    fn has_next_ticks(&self) -> bool {
        !self.next_ticks.is_empty()
    }
}

impl Drop for TimerRegistry {
    fn drop(&mut self) {
        for timer in self.timers.values() {
            let (lock, condition) = &*timer.cancellation;
            let mut cancelled = lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *cancelled = true;
            condition.notify_all();
        }
    }
}

/// Installs globals and returns the CommonJS `timers` exports.
pub(super) fn install(
    scope: &mut v8::PinScope,
    global: v8::Local<v8::Object>,
) -> Result<(), RuntimeError> {
    let native = v8::Function::builder(timer_callback)
        .build(scope)
        .ok_or_else(|| RuntimeError::Engine("could not create timer adapter".to_owned()))?;
    set_global(scope, global, "__pneTimersNative", native.into())?;
    let source = v8::String::new(scope, TIMER_API_SOURCE)
        .ok_or_else(|| RuntimeError::Engine("could not allocate timer facade".to_owned()))?;
    let script = v8::Script::compile(scope, source, None)
        .ok_or_else(|| RuntimeError::Engine("could not compile timer facade".to_owned()))?;
    let api = script
        .run(scope)
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| RuntimeError::Engine("could not initialize timer facade".to_owned()))?;
    set_global(scope, global, "__pneTimersApi", api.into())?;
    let source = v8::String::new(scope, TIMER_PROMISES_SOURCE).ok_or_else(|| {
        RuntimeError::Engine("could not allocate timer promises facade".to_owned())
    })?;
    let script = v8::Script::compile(scope, source, None).ok_or_else(|| {
        RuntimeError::Engine("could not compile timer promises facade".to_owned())
    })?;
    let promises = script
        .run(scope)
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| {
            RuntimeError::Engine("could not initialize timer promises facade".to_owned())
        })?;
    set_global(scope, global, "__pneTimersPromises", promises.into())
}

/// Installs Node-style next tick scheduling on the process object.
pub(super) fn install_process_next_tick(
    scope: &mut v8::PinScope,
    process: v8::Local<v8::Object>,
) -> Result<(), RuntimeError> {
    let function = v8::Function::builder(process_next_tick_callback)
        .build(scope)
        .ok_or_else(|| RuntimeError::Engine("could not create process.nextTick".to_owned()))?;
    let name = v8::String::new(scope, "nextTick")
        .ok_or_else(|| RuntimeError::Engine("could not allocate process.nextTick".to_owned()))?;
    if process
        .set(scope, name.into(), function.into())
        .unwrap_or(false)
    {
        Ok(())
    } else {
        Err(RuntimeError::Engine(
            "could not install process.nextTick".to_owned(),
        ))
    }
}

/// Makes this registry available to synchronous JavaScript execution.
pub(super) fn begin_execution(
    scope: &mut v8::PinScope,
    context: v8::Local<v8::Context>,
    registry: *mut TimerRegistry,
    isolate: *mut v8::Isolate,
) {
    let external = v8::External::new(scope, registry.cast());
    context.set_embedder_data(TIMER_STATE_EMBEDDER_SLOT, external.into());
    let isolate = v8::External::new(scope, isolate.cast());
    context.set_embedder_data(ISOLATE_EMBEDDER_SLOT, isolate.into());
}

/// Removes the active timer registry pointer from the context.
pub(super) fn end_execution(scope: &mut v8::PinScope, context: v8::Local<v8::Context>) {
    context.set_embedder_data(TIMER_STATE_EMBEDDER_SLOT, v8::undefined(scope).into());
    context.set_embedder_data(ISOLATE_EMBEDDER_SLOT, v8::undefined(scope).into());
}

fn perform_microtask_checkpoint(scope: &mut v8::PinScope) {
    let isolate_pointer = scope
        .get_current_context()
        .get_embedder_data(scope, ISOLATE_EMBEDDER_SLOT)
        .and_then(|value| value.try_cast::<v8::External>().ok())
        .map(|external| external.value().cast::<v8::Isolate>())
        .filter(|pointer| !pointer.is_null());
    if let Some(isolate_pointer) = isolate_pointer {
        // SAFETY: begin_execution installs the currently-entered isolate and
        // end_execution clears it before the isolate can be moved or dropped.
        unsafe { &mut *isolate_pointer }.perform_microtask_checkpoint();
    }
}

/// Returns the active timer registry pointer for top-level-await evaluation.
pub(super) fn active_registry(scope: &mut v8::PinScope) -> Option<*mut TimerRegistry> {
    scope
        .get_current_context()
        .get_embedder_data(scope, TIMER_STATE_EMBEDDER_SLOT)?
        .try_cast::<v8::External>()
        .ok()
        .map(|external| external.value().cast::<TimerRegistry>())
        .filter(|pointer| !pointer.is_null())
}

/// Returns resource types tracked by the active event-loop execution.
pub(super) fn active_resource_types(scope: &mut v8::PinScope) -> Vec<&'static str> {
    let Some(pointer) = active_registry(scope) else {
        return Vec::new();
    };
    // SAFETY: execution installs this registry pointer before invoking script
    // code and clears it before the registry can be moved or dropped.
    unsafe { &*pointer }.active_resource_types()
}

pub(super) fn queue_io<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    resolver: v8::Local<'s, v8::PromiseResolver>,
    resource_type: IoResourceType,
    work: impl FnOnce() -> Result<IoValue, String> + Send + 'static,
) -> Result<v8::Local<'s, v8::Promise>, String> {
    let pointer =
        active_registry(scope).ok_or_else(|| "host event loop is not active".to_owned())?;
    // SAFETY: the active registry is installed for the duration of this V8 execution.
    unsafe { &mut *pointer }.spawn_promise(scope, resolver, resource_type, work)
}

/// Runs queued timer callbacks on the isolate thread until no timers remain.
pub(super) fn run_pending(
    scope: &mut v8::PinScope,
    registry_pointer: *mut TimerRegistry,
) -> Result<(), RuntimeError> {
    v8::tc_scope!(let try_catch, scope);
    loop {
        loop {
            while let Some((callback, arguments)) =
                unsafe { &mut *registry_pointer }.take_next_tick(try_catch)
            {
                if callback
                    .call(try_catch, v8::undefined(try_catch).into(), &arguments)
                    .is_none()
                {
                    let exception = try_catch
                        .exception()
                        .and_then(|value| value.to_string(try_catch))
                        .map(|value| value.to_rust_string_lossy(try_catch))
                        .unwrap_or_else(|| "process.nextTick callback failed".to_owned());
                    return Err(RuntimeError::Engine(exception));
                }
            }
            perform_microtask_checkpoint(try_catch);
            if !unsafe { &*registry_pointer }.has_next_ticks() {
                break;
            }
        }
        if !unsafe { &*registry_pointer }.has_pending() {
            break;
        }
        let Some(message) = (unsafe { &*registry_pointer }).next_fired() else {
            break;
        };
        match message {
            HostMessage::Timer(id) => {
                let callback = unsafe { &mut *registry_pointer }.callback_for(try_catch, id);
                let Some(callback) = callback else { continue };
                if callback
                    .call(try_catch, v8::undefined(try_catch).into(), &[])
                    .is_none()
                {
                    let exception = try_catch
                        .exception()
                        .and_then(|exception| exception.to_string(try_catch))
                        .map(|exception| exception.to_rust_string_lossy(try_catch))
                        .unwrap_or_else(|| "timer callback failed".to_owned());
                    return Err(RuntimeError::Engine(exception));
                }
            }
            HostMessage::Complete(id, outcome) => {
                let resolver = unsafe { &mut *registry_pointer }.promises.remove(&id);
                let Some((resolver, _resource_type)) = resolver else {
                    continue;
                };
                let resolver = v8::Local::new(try_catch, resolver);
                match outcome {
                    Ok(HostValue::Bytes(bytes)) => {
                        let Some(value) = crate::node_buffer::from_bytes(try_catch, bytes) else {
                            return Err(RuntimeError::Engine(
                                "could not create Buffer from async file contents".to_owned(),
                            ));
                        };
                        let _ = resolver.resolve(try_catch, value);
                    }
                    Ok(HostValue::String(value)) => {
                        if let Some(value) = v8::String::new(try_catch, &value) {
                            let _ = resolver.resolve(try_catch, value.into());
                        }
                    }
                    Ok(HostValue::Strings(values)) => {
                        let Ok(length) = i32::try_from(values.len()) else {
                            return Err(RuntimeError::Engine(
                                "host result array exceeds V8 limits".to_owned(),
                            ));
                        };
                        let array = v8::Array::new(try_catch, length);
                        for (index, value) in values.iter().enumerate() {
                            let Ok(index) = u32::try_from(index) else {
                                continue;
                            };
                            let Some(value) = v8::String::new(try_catch, value) else {
                                continue;
                            };
                            let _ = array.set_index(try_catch, index, value.into());
                        }
                        let _ = resolver.resolve(try_catch, array.into());
                    }
                    Ok(HostValue::Stats(stats)) => {
                        let object = v8::Object::new(try_catch);
                        if !set_number_property(try_catch, object, "size", stats.size as f64)
                            || !set_number_property(try_catch, object, "mtimeMs", stats.modified_ms)
                        {
                            return Err(RuntimeError::Engine(
                                "could not create filesystem Stats".to_owned(),
                            ));
                        }
                        for (name, value) in [
                            ("isFile", stats.is_file),
                            ("isDirectory", stats.is_directory),
                            ("isSymbolicLink", stats.is_symlink),
                        ] {
                            let Some(key) = v8::String::new(try_catch, name) else {
                                continue;
                            };
                            let Some(function) = v8::Function::builder(stats_type_callback)
                                .data(v8::Boolean::new(try_catch, value).into())
                                .build(try_catch)
                            else {
                                continue;
                            };
                            let _ = object.set(try_catch, key.into(), function.into());
                        }
                        let _ = resolver.resolve(try_catch, object.into());
                    }
                    Ok(HostValue::Undefined) => {
                        let _ = resolver.resolve(try_catch, v8::undefined(try_catch).into());
                    }
                    Err(message) => {
                        let error = v8::String::new(try_catch, &message)
                            .map(|message| v8::Exception::error(try_catch, message));
                        if let Some(error) = error {
                            let _ = resolver.reject(try_catch, error);
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[allow(clippy::needless_pass_by_value)]
fn process_next_tick_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    _result: v8::ReturnValue,
) {
    let Ok(callback) = v8::Local::<v8::Function>::try_from(arguments.get(0)) else {
        throw_error(scope, "process.nextTick callback must be a function");
        return;
    };
    let Some(pointer) = active_registry(scope) else {
        throw_error(scope, "process.nextTick host is not active");
        return;
    };
    let values = (1..arguments.length())
        .map(|index| arguments.get(index))
        .collect();
    // SAFETY: execution installs this registry for the active V8 call.
    unsafe { &mut *pointer }.enqueue_next_tick(scope, callback, values);
}

/// Returns CommonJS exports for `timers`.
pub(super) fn commonjs_exports<'s>(
    scope: &mut v8::PinScope<'s, '_>,
) -> Result<v8::Local<'s, v8::Object>, String> {
    let global = scope.get_current_context().global(scope);
    let name = v8::String::new(scope, "__pneTimersApi")
        .ok_or_else(|| "could not allocate timer API name".to_owned())?;
    global
        .get(scope, name.into())
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| "timer API is unavailable".to_owned())
}

/// Returns CommonJS exports for `timers/promises`.
pub(super) fn promises_exports<'s>(
    scope: &mut v8::PinScope<'s, '_>,
) -> Result<v8::Local<'s, v8::Object>, String> {
    let global = scope.get_current_context().global(scope);
    let name = v8::String::new(scope, "__pneTimersPromises")
        .ok_or_else(|| "could not allocate timer promises API name".to_owned())?;
    global
        .get(scope, name.into())
        .and_then(|value| value.to_object(scope))
        .ok_or_else(|| "timer promises API is unavailable".to_owned())
}

#[allow(clippy::needless_pass_by_value)]
fn timer_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    let Some(operation) = string_argument(scope, &arguments, 0) else {
        throw_error(scope, "timer operation is missing");
        return;
    };
    let context = scope.get_current_context();
    let Some(external) = context
        .get_embedder_data(scope, TIMER_STATE_EMBEDDER_SLOT)
        .and_then(|value| value.try_cast::<v8::External>().ok())
    else {
        throw_error(scope, "timer host is not active");
        return;
    };
    let registry_pointer = external.value().cast::<TimerRegistry>();
    if registry_pointer.is_null() {
        throw_error(scope, "timer host is not active");
        return;
    }
    // SAFETY: execution installs this pointer for the synchronous V8 call and
    // clears it before the registry can be moved or dropped.
    let registry = unsafe { &mut *registry_pointer };
    match operation.as_str() {
        "schedule" => {
            let Ok(callback) = v8::Local::<v8::Function>::try_from(arguments.get(1)) else {
                throw_error(scope, "timer callback must be a function");
                return;
            };
            let delay = arguments.get(2).number_value(scope).unwrap_or(0.0).max(0.0);
            let repeats = arguments.get(3).boolean_value(scope);
            match registry.add(scope, callback, delay, repeats) {
                Ok(id) => result.set(v8::Number::new(scope, id as f64).into()),
                Err(error) => throw_error(scope, &error),
            }
        }
        "clear" => {
            let id = arguments.get(1).number_value(scope).unwrap_or(-1.0);
            if id.is_finite() && id >= 0.0 && id.fract() == 0.0 {
                registry.cancel(id as u64);
            }
        }
        _ => throw_error(scope, "unknown timer operation"),
    }
}

fn string_argument(
    scope: &mut v8::PinScope,
    arguments: &v8::FunctionCallbackArguments,
    index: i32,
) -> Option<String> {
    let value = arguments.get(index);
    value
        .is_string()
        .then(|| {
            value
                .to_string(scope)
                .map(|string| string.to_rust_string_lossy(scope))
        })
        .flatten()
}

fn set_global(
    scope: &mut v8::PinScope,
    global: v8::Local<v8::Object>,
    name: &str,
    value: v8::Local<v8::Value>,
) -> Result<(), RuntimeError> {
    let name = v8::String::new(scope, name)
        .ok_or_else(|| RuntimeError::Engine("could not allocate timer property".to_owned()))?;
    if global.set(scope, name.into(), value).unwrap_or(false) {
        Ok(())
    } else {
        Err(RuntimeError::Engine(
            "could not install timer property".to_owned(),
        ))
    }
}

fn throw_error(scope: &mut v8::PinScope, message: &str) {
    if let Some(message) = v8::String::new(scope, message) {
        scope.throw_exception(v8::Exception::error(scope, message));
    }
}

fn set_number_property(
    scope: &mut v8::PinScope,
    object: v8::Local<v8::Object>,
    name: &str,
    value: f64,
) -> bool {
    let Some(name) = v8::String::new(scope, name) else {
        return false;
    };
    object
        .set(scope, name.into(), v8::Number::new(scope, value).into())
        .unwrap_or(false)
}

#[allow(clippy::needless_pass_by_value)]
fn stats_type_callback(
    _scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    result.set(arguments.data());
}
