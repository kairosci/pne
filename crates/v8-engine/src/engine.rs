use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;

use engine_core::module_graph::{ModuleFormat, ModuleLoader, ModuleSource};
use engine_core::runtime::{EngineBackend, RuntimeConfig, RuntimeError};

static PLATFORM_WORKERS: OnceLock<usize> = OnceLock::new();
static PROCESS_START: OnceLock<Instant> = OnceLock::new();
const SUPPORTED_NODE_BUILTINS: &[&str] = &[
    "module",
    "path",
    "os",
    "process",
    "fs",
    "fs/promises",
    "events",
    "assert",
    "assert/strict",
    "util",
    "url",
    "crypto",
    "buffer",
    "timers",
    "timers/promises",
];

/// A V8 backend with one persistent isolate and JavaScript context.
///
/// # Examples
///
/// Start this backend through `engine_core::runtime::Runtime`.
///
/// # Errors
///
/// Initialization or execution errors are reported as [`RuntimeError`].
///
/// # Panics
///
/// This type does not intentionally panic.
#[derive(Default)]
pub struct V8Engine {
    isolate: Option<v8::OwnedIsolate>,
    context: Option<v8::Global<v8::Context>>,
    timers: Option<crate::node_timers::TimerRegistry>,
}

impl EngineBackend for V8Engine {
    fn initialize(&mut self, config: &RuntimeConfig) -> Result<(), RuntimeError> {
        initialize_platform(config.worker_threads())?;
        PROCESS_START.get_or_init(Instant::now);

        let params = match config.max_heap_bytes() {
            // Keep V8's initial size choice while enforcing the configured hard maximum.
            Some(limit) => v8::CreateParams::default().heap_limits(0, limit),
            None => v8::CreateParams::default(),
        };
        let isolate = self.isolate.insert(v8::Isolate::new(params));
        isolate.set_microtasks_policy(v8::MicrotasksPolicy::Explicit);
        isolate.set_host_import_module_dynamically_callback(dynamic_import_callback);
        isolate.set_host_initialize_import_meta_object_callback(initialize_import_meta_callback);
        self.timers = Some(crate::node_timers::TimerRegistry::new());
        v8::scope!(let scope, isolate);

        let context = v8::Context::new(scope, Default::default());
        v8::scope_with_context!(let context_scope, scope, context);

        let json_cache_source =
            v8::String::new(context_scope, "Object.create(null)").ok_or_else(|| {
                RuntimeError::Engine("could not allocate JSON cache source".to_owned())
            })?;
        let json_cache_script = v8::Script::compile(context_scope, json_cache_source, None)
            .ok_or_else(|| RuntimeError::Engine("could not compile JSON cache".to_owned()))?;
        let json_cache = json_cache_script
            .run(context_scope)
            .ok_or_else(|| RuntimeError::Engine("could not initialize JSON cache".to_owned()))?;
        let global = context_scope.get_current_context().global(context_scope);
        let json_cache_name = v8::String::new(context_scope, "__pneJsonModuleCache")
            .ok_or_else(|| RuntimeError::Engine("could not allocate JSON cache name".to_owned()))?;
        if !global
            .set(context_scope, json_cache_name.into(), json_cache)
            .unwrap_or(false)
        {
            return Err(RuntimeError::Engine(
                "could not install JSON cache".to_owned(),
            ));
        }

        let console = v8::Object::new(context_scope);
        let log_name = v8::String::new(context_scope, "log")
            .ok_or_else(|| RuntimeError::Engine("could not allocate V8 string".to_owned()))?;
        let error_name = v8::String::new(context_scope, "error")
            .ok_or_else(|| RuntimeError::Engine("could not allocate V8 string".to_owned()))?;
        let log_function = v8::Function::builder(console_log_callback)
            .build(context_scope)
            .ok_or_else(|| RuntimeError::Engine("could not create console.log".to_owned()))?;
        let error_function = v8::Function::builder(console_error_callback)
            .build(context_scope)
            .ok_or_else(|| RuntimeError::Engine("could not create console.error".to_owned()))?;
        if !console
            .set(context_scope, log_name.into(), log_function.into())
            .unwrap_or(false)
            || !console
                .set(context_scope, error_name.into(), error_function.into())
                .unwrap_or(false)
        {
            return Err(RuntimeError::Engine(
                "could not install console methods".to_owned(),
            ));
        }

        let console_name = v8::String::new(context_scope, "console")
            .ok_or_else(|| RuntimeError::Engine("could not allocate V8 string".to_owned()))?;
        let global = context.global(context_scope);
        if !global
            .set(context_scope, console_name.into(), console.into())
            .unwrap_or(false)
        {
            return Err(RuntimeError::Engine(
                "could not install global console object".to_owned(),
            ));
        }
        let queue_microtask = v8::Function::builder(queue_microtask_callback)
            .build(context_scope)
            .ok_or_else(|| RuntimeError::Engine("could not create queueMicrotask".to_owned()))?;
        let queue_microtask_name =
            v8::String::new(context_scope, "queueMicrotask").ok_or_else(|| {
                RuntimeError::Engine("could not allocate queueMicrotask name".to_owned())
            })?;
        if !global
            .set(
                context_scope,
                queue_microtask_name.into(),
                queue_microtask.into(),
            )
            .unwrap_or(false)
        {
            return Err(RuntimeError::Engine(
                "could not install queueMicrotask".to_owned(),
            ));
        }
        let process_info = node_compat::process::ProcessInfo::capture()
            .map_err(|error| RuntimeError::Engine(error.to_string()))?;
        let process = create_process_object(context_scope, &process_info)?;
        let process_name = v8::String::new(context_scope, "process")
            .ok_or_else(|| RuntimeError::Engine("could not allocate process name".to_owned()))?;
        if !global
            .set(context_scope, process_name.into(), process.into())
            .unwrap_or(false)
        {
            return Err(RuntimeError::Engine(
                "could not install global process object".to_owned(),
            ));
        }
        crate::node_timers::install_process_next_tick(context_scope, process)?;
        let capability_source = v8::String::new(
            context_scope,
            "() => { let resolve, reject; const promise = new Promise((res, rej) => { resolve = res; reject = rej; }); return { promise, resolve, reject }; }",
        )
        .ok_or_else(|| RuntimeError::Engine("could not allocate promise capability".to_owned()))?;
        let capability_script = v8::Script::compile(context_scope, capability_source, None)
            .ok_or_else(|| {
                RuntimeError::Engine("could not compile promise capability".to_owned())
            })?;
        let capability_factory = capability_script.run(context_scope).ok_or_else(|| {
            RuntimeError::Engine("could not create promise capability".to_owned())
        })?;
        let capability_name = v8::String::new(context_scope, "__pneCreatePromiseCapability")
            .ok_or_else(|| {
                RuntimeError::Engine("could not allocate promise capability name".to_owned())
            })?;
        if !global
            .set(context_scope, capability_name.into(), capability_factory)
            .unwrap_or(false)
        {
            return Err(RuntimeError::Engine(
                "could not install promise capability".to_owned(),
            ));
        }
        let module_api = v8::Object::new(context_scope);
        let create_require = v8::Function::builder(module_create_require_callback)
            .build(context_scope)
            .ok_or_else(|| {
                RuntimeError::Engine("could not create module.createRequire".to_owned())
            })?;
        let is_builtin = v8::Function::builder(module_is_builtin_callback)
            .build(context_scope)
            .ok_or_else(|| RuntimeError::Engine("could not create module.isBuiltin".to_owned()))?;
        let find_package_json = v8::Function::builder(module_find_package_json_callback)
            .build(context_scope)
            .ok_or_else(|| {
                RuntimeError::Engine("could not create module.findPackageJSON".to_owned())
            })?;
        set_object_property(
            context_scope,
            module_api,
            "createRequire",
            create_require.into(),
        )?;
        set_object_property(context_scope, module_api, "isBuiltin", is_builtin.into())?;
        set_object_property(
            context_scope,
            module_api,
            "findPackageJSON",
            find_package_json.into(),
        )?;
        let builtin_count = i32::try_from(SUPPORTED_NODE_BUILTINS.len()).map_err(|_| {
            RuntimeError::Engine("node:module builtin list exceeds V8 array limits".to_owned())
        })?;
        let builtin_modules = v8::Array::new(context_scope, builtin_count);
        for (index, builtin) in SUPPORTED_NODE_BUILTINS.iter().enumerate() {
            let index = u32::try_from(index).map_err(|_| {
                RuntimeError::Engine("node:module builtin list exceeds V8 array limits".to_owned())
            })?;
            let builtin = v8_string(context_scope, builtin, "node:module builtin name")?;
            if !builtin_modules
                .set_index(context_scope, index, builtin.into())
                .unwrap_or(false)
            {
                return Err(RuntimeError::Engine(
                    "could not populate node:module builtin list".to_owned(),
                ));
            }
        }
        set_object_property(
            context_scope,
            module_api,
            "builtinModules",
            builtin_modules.into(),
        )?;
        set_object_property(context_scope, global, "__pneModuleApi", module_api.into())?;
        let path_function = v8::Function::builder(node_path_callback)
            .build(context_scope)
            .ok_or_else(|| RuntimeError::Engine("could not create node:path adapter".to_owned()))?;
        let path_name = v8::String::new(context_scope, "__pnePath")
            .ok_or_else(|| RuntimeError::Engine("could not allocate node:path name".to_owned()))?;
        if !global
            .set(context_scope, path_name.into(), path_function.into())
            .unwrap_or(false)
        {
            return Err(RuntimeError::Engine(
                "could not install node:path adapter".to_owned(),
            ));
        }
        let os_function = v8::Function::builder(node_os_callback)
            .build(context_scope)
            .ok_or_else(|| RuntimeError::Engine("could not create node:os adapter".to_owned()))?;
        let os_name = v8::String::new(context_scope, "__pneOs")
            .ok_or_else(|| RuntimeError::Engine("could not allocate node:os name".to_owned()))?;
        if !global
            .set(context_scope, os_name.into(), os_function.into())
            .unwrap_or(false)
        {
            return Err(RuntimeError::Engine(
                "could not install node:os adapter".to_owned(),
            ));
        }
        crate::node_fs::install(context_scope, global)?;
        crate::node_fs_promises::install(context_scope, global)?;
        crate::node_events::install(context_scope, global)?;
        crate::node_assert::install(context_scope, global)?;
        crate::node_util::install(context_scope, global)?;
        crate::node_url::install(context_scope, global)?;
        crate::node_crypto::install(context_scope, global)?;
        crate::node_buffer::install(context_scope, global)?;
        crate::node_timers::install(context_scope, global)?;
        let cjs_loader = v8::Function::builder(esm_commonjs_import_callback)
            .build(context_scope)
            .ok_or_else(|| {
                RuntimeError::Engine("could not create ESM/CommonJS adapter".to_owned())
            })?;
        let cjs_loader_name = v8::String::new(context_scope, "__pneLoadCjs").ok_or_else(|| {
            RuntimeError::Engine("could not allocate ESM/CommonJS adapter name".to_owned())
        })?;
        if !global
            .set(context_scope, cjs_loader_name.into(), cjs_loader.into())
            .unwrap_or(false)
        {
            return Err(RuntimeError::Engine(
                "could not install ESM/CommonJS adapter".to_owned(),
            ));
        }
        self.context = Some(v8::Global::new(context_scope, context));
        Ok(())
    }

    fn execute(&mut self, source: &str) -> Result<String, RuntimeError> {
        let timer_pointer = self
            .timers
            .as_mut()
            .map(std::ptr::from_mut)
            .ok_or(RuntimeError::EngineNotInitialized)?;
        let isolate = self
            .isolate
            .as_mut()
            .ok_or(RuntimeError::EngineNotInitialized)?;
        let isolate_pointer = std::ptr::from_mut(isolate.as_mut());
        let context = self
            .context
            .as_ref()
            .ok_or(RuntimeError::EngineNotInitialized)?;

        v8::scope_with_context!(let scope, isolate, context);
        let context = scope.get_current_context();
        v8::tc_scope!(let try_catch, scope);
        crate::node_timers::begin_execution(try_catch, context, timer_pointer, isolate_pointer);

        let result = (|| {
            let code = v8::String::new(try_catch, source)
                .ok_or_else(|| RuntimeError::Engine("could not allocate V8 string".to_owned()))?;
            let Some(script) = v8::Script::compile(try_catch, code, None) else {
                let exception = try_catch
                    .exception()
                    .and_then(|exception| exception.to_string(try_catch))
                    .map(|exception| exception.to_rust_string_lossy(try_catch))
                    .unwrap_or_else(|| "JavaScript compilation failed".to_owned());
                return Err(RuntimeError::Engine(exception));
            };
            let Some(result) = script.run(try_catch) else {
                let exception = try_catch
                    .exception()
                    .and_then(|exception| exception.to_string(try_catch))
                    .map(|exception| exception.to_rust_string_lossy(try_catch))
                    .unwrap_or_else(|| "JavaScript execution failed".to_owned());
                return Err(RuntimeError::Engine(exception));
            };
            let result = result.to_string(try_catch).ok_or_else(|| {
                RuntimeError::Engine("could not convert JavaScript result".to_owned())
            })?;
            Ok(result.to_rust_string_lossy(try_catch))
        })();
        let result = match result {
            Ok(value) => crate::node_timers::run_pending(try_catch, timer_pointer).map(|()| value),
            Err(error) => Err(error),
        };
        crate::node_timers::end_execution(try_catch, context);
        result
    }

    fn execute_with_loader(
        &mut self,
        source: &str,
        referrer: &Path,
        loader: &mut dyn ModuleLoader,
    ) -> Result<String, RuntimeError> {
        let timer_pointer = self
            .timers
            .as_mut()
            .map(std::ptr::from_mut)
            .ok_or(RuntimeError::EngineNotInitialized)?;
        let isolate = self
            .isolate
            .as_mut()
            .ok_or(RuntimeError::EngineNotInitialized)?;
        let isolate_pointer = std::ptr::from_mut(isolate.as_mut());
        let context = self
            .context
            .as_ref()
            .ok_or(RuntimeError::EngineNotInitialized)?;
        v8::scope_with_context!(let scope, isolate, context);
        let context = scope.get_current_context();
        crate::node_timers::begin_execution(scope, context, timer_pointer, isolate_pointer);
        let state = Box::new(RefCell::new(ModuleExecution {
            loader,
            main_module: None,
            modules: HashMap::new(),
            paths_by_script_id: HashMap::new(),
            commonjs_sources: HashMap::new(),
            commonjs_modules: HashMap::new(),
        }));
        let state_pointer = Box::into_raw(state);
        let external = v8::External::new(scope, state_pointer.cast::<c_void>());
        context.set_embedder_data(MODULE_LOADER_EMBEDDER_SLOT, external.into());
        set_execution_kind(scope, context, MODULE_EXECUTION_KIND_ESM);

        v8::tc_scope!(let try_catch, scope);
        let result = (|| {
            let code = v8::String::new(try_catch, source)
                .ok_or_else(|| RuntimeError::Engine("could not allocate V8 string".to_owned()))?;
            let resource_name = v8::String::new(try_catch, &referrer.to_string_lossy())
                .ok_or_else(|| {
                    RuntimeError::Engine("could not allocate script referrer".to_owned())
                })?;
            let origin = v8::ScriptOrigin::new(
                try_catch,
                resource_name.into(),
                0,
                0,
                false,
                -1,
                None,
                false,
                false,
                false,
                None,
            );
            let Some(script) = v8::Script::compile(try_catch, code, Some(&origin)) else {
                let exception = try_catch
                    .exception()
                    .and_then(|value| value.to_string(try_catch))
                    .map(|value| value.to_rust_string_lossy(try_catch))
                    .unwrap_or_else(|| "JavaScript compilation failed".to_owned());
                return Err(RuntimeError::Engine(exception));
            };
            let Some(value) = script.run(try_catch) else {
                let exception = try_catch
                    .exception()
                    .and_then(|value| value.to_string(try_catch))
                    .map(|value| value.to_rust_string_lossy(try_catch))
                    .unwrap_or_else(|| "JavaScript execution failed".to_owned());
                return Err(RuntimeError::Engine(exception));
            };
            let value = value.to_string(try_catch).ok_or_else(|| {
                RuntimeError::Engine("could not convert JavaScript result".to_owned())
            })?;
            Ok(value.to_rust_string_lossy(try_catch))
        })();
        let result = match result {
            Ok(value) => crate::node_timers::run_pending(try_catch, timer_pointer).map(|()| value),
            Err(error) => Err(error),
        };
        context.set_embedder_data(MODULE_LOADER_EMBEDDER_SLOT, v8::undefined(try_catch).into());
        set_execution_kind(try_catch, context, MODULE_EXECUTION_KIND_NONE);
        crate::node_timers::end_execution(try_catch, context);
        // SAFETY: the module loader slot is cleared after execution returns.
        unsafe { drop(Box::from_raw(state_pointer)) };
        result
    }

    fn execute_module(
        &mut self,
        root: ModuleSource,
        loader: &mut dyn ModuleLoader,
    ) -> Result<String, RuntimeError> {
        let timer_pointer = self
            .timers
            .as_mut()
            .map(std::ptr::from_mut)
            .ok_or(RuntimeError::EngineNotInitialized)?;
        let isolate = self
            .isolate
            .as_mut()
            .ok_or(RuntimeError::EngineNotInitialized)?;
        let isolate_pointer = std::ptr::from_mut(isolate.as_mut());
        let context = self
            .context
            .as_ref()
            .ok_or(RuntimeError::EngineNotInitialized)?;

        v8::scope_with_context!(let scope, isolate, context);
        let context = scope.get_current_context();
        crate::node_timers::begin_execution(scope, context, timer_pointer, isolate_pointer);
        let main_module = root.path.clone();
        let state = Box::new(RefCell::new(ModuleExecution {
            loader,
            main_module: Some(main_module),
            modules: HashMap::new(),
            paths_by_script_id: HashMap::new(),
            commonjs_sources: HashMap::new(),
            commonjs_modules: HashMap::new(),
        }));
        let state_pointer = Box::into_raw(state);
        let external = v8::External::new(scope, state_pointer.cast::<c_void>());
        context.set_embedder_data(MODULE_LOADER_EMBEDDER_SLOT, external.into());
        set_execution_kind(scope, context, MODULE_EXECUTION_KIND_ESM);

        let result = execute_module_graph(scope, state_pointer, root, true);
        let result = match result {
            Ok(value) => crate::node_timers::run_pending(scope, timer_pointer).map(|()| value),
            Err(error) => Err(error),
        };

        context.set_embedder_data(MODULE_LOADER_EMBEDDER_SLOT, v8::undefined(scope).into());
        set_execution_kind(scope, context, MODULE_EXECUTION_KIND_NONE);
        crate::node_timers::end_execution(scope, context);
        // SAFETY: the pointer was produced by Box::into_raw immediately above,
        // and the synchronous V8 instantiate/evaluate call has returned.
        unsafe { drop(Box::from_raw(state_pointer)) };
        result
    }

    fn execute_commonjs(
        &mut self,
        root: ModuleSource,
        loader: &mut dyn ModuleLoader,
    ) -> Result<String, RuntimeError> {
        let timer_pointer = self
            .timers
            .as_mut()
            .map(std::ptr::from_mut)
            .ok_or(RuntimeError::EngineNotInitialized)?;
        let isolate = self
            .isolate
            .as_mut()
            .ok_or(RuntimeError::EngineNotInitialized)?;
        let isolate_pointer = std::ptr::from_mut(isolate.as_mut());
        let context = self
            .context
            .as_ref()
            .ok_or(RuntimeError::EngineNotInitialized)?;
        v8::scope_with_context!(let scope, isolate, context);
        let context = scope.get_current_context();
        crate::node_timers::begin_execution(scope, context, timer_pointer, isolate_pointer);
        let state = Box::new(RefCell::new(CommonJsExecution {
            loader,
            modules: HashMap::new(),
            esm_modules: HashMap::new(),
            commonjs_sources: HashMap::new(),
        }));
        let state_pointer = Box::into_raw(state);
        let external = v8::External::new(scope, state_pointer.cast::<c_void>());
        context.set_embedder_data(MODULE_LOADER_EMBEDDER_SLOT, external.into());
        set_execution_kind(scope, context, MODULE_EXECUTION_KIND_COMMONJS);
        let result = execute_commonjs_graph(scope, state_pointer, root);
        let result = match result {
            Ok(value) => crate::node_timers::run_pending(scope, timer_pointer).map(|()| value),
            Err(error) => Err(error),
        };
        context.set_embedder_data(MODULE_LOADER_EMBEDDER_SLOT, v8::undefined(scope).into());
        set_execution_kind(scope, context, MODULE_EXECUTION_KIND_NONE);
        crate::node_timers::end_execution(scope, context);
        // SAFETY: the embedder slot is cleared after synchronous execution, so
        // escaped require functions cannot access this state after it is dropped.
        unsafe { drop(Box::from_raw(state_pointer)) };
        result
    }
}

impl V8Engine {
    /// Returns the integer status assigned to `process.exitCode`.
    ///
    /// # Examples
    ///
    /// Read the process exit status after executing JavaScript.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method does not panic.
    pub fn exit_code(&mut self) -> u8 {
        let (Some(isolate), Some(context)) = (self.isolate.as_mut(), self.context.as_ref()) else {
            return 0;
        };
        v8::scope!(let scope, isolate);
        let context = v8::Local::new(scope, context);
        v8::scope_with_context!(let context_scope, scope, context);
        let global = context.global(context_scope);
        let Some(process_name) = v8::String::new(context_scope, "process") else {
            return 0;
        };
        let Some(process) = global
            .get(context_scope, process_name.into())
            .and_then(|value| value.try_cast::<v8::Object>().ok())
        else {
            return 0;
        };
        let Some(exit_code_name) = v8::String::new(context_scope, "exitCode") else {
            return 0;
        };
        process
            .get(context_scope, exit_code_name.into())
            .and_then(|value| value.integer_value(context_scope))
            .map_or(0, |code| code as u8)
    }
}

const MODULE_LOADER_EMBEDDER_SLOT: i32 = 1;
const MODULE_EXECUTION_KIND_SLOT: i32 = 2;
const MODULE_EXECUTION_KIND_NONE: i32 = -1;
const MODULE_EXECUTION_KIND_COMMONJS: i32 = 0;
const MODULE_EXECUTION_KIND_ESM: i32 = 1;
const COMMONJS_REFERRER_EMBEDDER_SLOT: i32 = 3;

fn set_execution_kind(scope: &mut v8::PinScope, context: v8::Local<v8::Context>, kind: i32) {
    let value = v8::Integer::new(scope, kind);
    context.set_embedder_data(MODULE_EXECUTION_KIND_SLOT, value.into());
}

#[allow(clippy::needless_pass_by_value)]
fn queue_microtask_callback(
    scope: &mut v8::PinScope,
    mut arguments: v8::FunctionCallbackArguments,
    _result: v8::ReturnValue,
) {
    let callback = arguments.get(0);
    let Ok(callback) = v8::Local::<v8::Function>::try_from(callback) else {
        if let Some(message) = v8::String::new(scope, "queueMicrotask expects a function") {
            scope.throw_exception(v8::Exception::type_error(scope, message));
        }
        return;
    };
    // SAFETY: this callback runs synchronously inside the active isolate.
    unsafe { arguments.get_isolate() }.enqueue_microtask(callback);
}

fn current_execution_kind(scope: &mut v8::PinScope) -> i32 {
    scope
        .get_current_context()
        .get_embedder_data(scope, MODULE_EXECUTION_KIND_SLOT)
        .and_then(|value| value.int32_value(scope))
        .unwrap_or(MODULE_EXECUTION_KIND_NONE)
}

struct ModuleExecution<'a> {
    loader: &'a mut dyn ModuleLoader,
    main_module: Option<PathBuf>,
    modules: HashMap<PathBuf, v8::Global<v8::Module>>,
    paths_by_script_id: HashMap<i32, PathBuf>,
    commonjs_sources: HashMap<PathBuf, ModuleSource>,
    commonjs_modules: HashMap<PathBuf, v8::Global<v8::Object>>,
}

struct CommonJsExecution<'a> {
    loader: &'a mut dyn ModuleLoader,
    modules: HashMap<PathBuf, v8::Global<v8::Object>>,
    esm_modules: HashMap<PathBuf, v8::Global<v8::Module>>,
    commonjs_sources: HashMap<PathBuf, ModuleSource>,
}

fn create_process_object<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    info: &node_compat::process::ProcessInfo,
) -> Result<v8::Local<'s, v8::Object>, RuntimeError> {
    let process = v8::Object::new(scope);
    set_object_property(
        scope,
        process,
        "pid",
        v8::Number::new(scope, f64::from(info.process_id())).into(),
    )?;
    #[cfg(unix)]
    set_object_property(
        scope,
        process,
        "ppid",
        v8::Number::new(scope, f64::from(node_compat::process::parent_process_id())).into(),
    )?;
    set_object_property(
        scope,
        process,
        "exitCode",
        v8::Number::new(scope, 0.0).into(),
    )?;
    set_object_string(
        scope,
        process,
        "execPath",
        &info.executable().to_string_lossy(),
        "process.execPath",
    )?;
    let argv0 = info.arguments().first().map_or_else(
        || info.executable().to_string_lossy(),
        |value| value.to_string_lossy(),
    );
    set_object_string(scope, process, "argv0", &argv0, "process.argv0")?;
    set_object_string(
        scope,
        process,
        "platform",
        node_compat::os::platform(),
        "process.platform",
    )?;
    set_object_string(
        scope,
        process,
        "arch",
        node_compat::os::architecture(),
        "process.arch",
    )?;

    let argument_count = i32::try_from(info.arguments().len())
        .map_err(|_| RuntimeError::Engine("process.argv exceeds the V8 array limit".to_owned()))?;
    let arguments = v8::Array::new(scope, argument_count);
    for (index, argument) in info.arguments().iter().enumerate() {
        let index = u32::try_from(index).map_err(|_| {
            RuntimeError::Engine("process.argv exceeds the V8 array limit".to_owned())
        })?;
        let argument = v8_string(scope, &argument.to_string_lossy(), "process.argv")?;
        if !arguments
            .set_index(scope, index, argument.into())
            .unwrap_or(false)
        {
            return Err(RuntimeError::Engine(
                "could not populate process.argv".to_owned(),
            ));
        }
    }
    set_object_property(scope, process, "argv", arguments.into())?;
    set_object_property(scope, process, "execArgv", v8::Array::new(scope, 0).into())?;

    let environment = v8::Object::new(scope);
    for (key, value) in info.environment() {
        let key = v8_string(scope, &key.to_string_lossy(), "process.env key")?;
        let value = v8_string(scope, &value.to_string_lossy(), "process.env value")?;
        if !environment
            .create_data_property(scope, key.into(), value.into())
            .unwrap_or(false)
        {
            return Err(RuntimeError::Engine(
                "could not populate process.env".to_owned(),
            ));
        }
    }
    set_object_property(scope, process, "env", environment.into())?;

    let cwd = v8::Function::builder(process_cwd_callback)
        .build(scope)
        .ok_or_else(|| RuntimeError::Engine("could not create process.cwd".to_owned()))?;
    set_object_property(scope, process, "cwd", cwd.into())?;
    let chdir = v8::Function::builder(process_chdir_callback)
        .build(scope)
        .ok_or_else(|| RuntimeError::Engine("could not create process.chdir".to_owned()))?;
    set_object_property(scope, process, "chdir", chdir.into())?;
    let uptime = v8::Function::builder(process_uptime_callback)
        .build(scope)
        .ok_or_else(|| RuntimeError::Engine("could not create process.uptime".to_owned()))?;
    set_object_property(scope, process, "uptime", uptime.into())?;
    let cpu_usage = v8::Function::builder(process_cpu_usage_callback)
        .build(scope)
        .ok_or_else(|| RuntimeError::Engine("could not create process.cpuUsage".to_owned()))?;
    set_object_property(scope, process, "cpuUsage", cpu_usage.into())?;
    for operation in ["availableMemory", "constrainedMemory"] {
        let operation_name = v8_string(scope, operation, "process memory operation")?;
        let function = v8::Function::builder(process_memory_callback)
            .data(operation_name.into())
            .build(scope)
            .ok_or_else(|| RuntimeError::Engine(format!("could not create process.{operation}")))?;
        set_object_property(scope, process, operation, function.into())?;
    }
    let memory_usage = v8::Function::builder(process_memory_usage_callback)
        .build(scope)
        .ok_or_else(|| RuntimeError::Engine("could not create process.memoryUsage".to_owned()))?;
    set_object_property(scope, process, "memoryUsage", memory_usage.into())?;
    let active_resources = v8::Function::builder(process_active_resources_callback)
        .build(scope)
        .ok_or_else(|| {
            RuntimeError::Engine("could not create process.getActiveResourcesInfo".to_owned())
        })?;
    set_object_property(
        scope,
        process,
        "getActiveResourcesInfo",
        active_resources.into(),
    )?;
    #[cfg(all(unix, not(target_os = "android")))]
    {
        let resource_usage = v8::Function::builder(process_resource_usage_callback)
            .build(scope)
            .ok_or_else(|| {
                RuntimeError::Engine("could not create process.resourceUsage".to_owned())
            })?;
        set_object_property(scope, process, "resourceUsage", resource_usage.into())?;
    }
    let hrtime = v8::Function::builder(process_hrtime_callback)
        .build(scope)
        .ok_or_else(|| RuntimeError::Engine("could not create process.hrtime".to_owned()))?;
    let hrtime_bigint = v8::Function::builder(process_hrtime_bigint_callback)
        .build(scope)
        .ok_or_else(|| RuntimeError::Engine("could not create process.hrtime.bigint".to_owned()))?;
    let bigint_name = v8_string(scope, "bigint", "process.hrtime.bigint")?;
    if !hrtime
        .set(scope, bigint_name.into(), hrtime_bigint.into())
        .unwrap_or(false)
    {
        return Err(RuntimeError::Engine(
            "could not install process.hrtime.bigint".to_owned(),
        ));
    }
    set_object_property(scope, process, "hrtime", hrtime.into())?;
    #[cfg(unix)]
    for operation in ["getuid", "geteuid", "getgid", "getegid", "getgroups"] {
        let operation_name = v8_string(scope, operation, "process identity operation")?;
        let function = v8::Function::builder(process_identity_callback)
            .data(operation_name.into())
            .build(scope)
            .ok_or_else(|| RuntimeError::Engine(format!("could not create process.{operation}")))?;
        set_object_property(scope, process, operation, function.into())?;
    }
    Ok(process)
}

fn v8_string<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    value: &str,
    label: &str,
) -> Result<v8::Local<'s, v8::String>, RuntimeError> {
    v8::String::new(scope, value)
        .ok_or_else(|| RuntimeError::Engine(format!("could not allocate {label}")))
}

fn set_object_property(
    scope: &mut v8::PinScope,
    object: v8::Local<v8::Object>,
    name: &str,
    value: v8::Local<v8::Value>,
) -> Result<(), RuntimeError> {
    let name = v8::String::new(scope, name).ok_or_else(|| {
        RuntimeError::Engine("could not allocate process property name".to_owned())
    })?;
    if object.set(scope, name.into(), value).unwrap_or(false) {
        Ok(())
    } else {
        Err(RuntimeError::Engine(
            "could not set process property".to_owned(),
        ))
    }
}

fn set_object_string(
    scope: &mut v8::PinScope,
    object: v8::Local<v8::Object>,
    name: &str,
    value: &str,
    label: &str,
) -> Result<(), RuntimeError> {
    let value = v8_string(scope, value, label)?;
    set_object_property(scope, object, name, value.into())
}

#[allow(clippy::needless_pass_by_value)]
fn process_cwd_callback(
    scope: &mut v8::PinScope,
    _arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    match std::env::current_dir() {
        Ok(path) => {
            if let Some(value) = v8::String::new(scope, &path.to_string_lossy()) {
                result.set(value.into());
            }
        }
        Err(error) => {
            if let Some(message) = v8::String::new(scope, &error.to_string()) {
                scope.throw_exception(v8::Exception::error(scope, message));
            }
        }
    }
}

#[allow(clippy::needless_pass_by_value)]
fn process_chdir_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    _result: v8::ReturnValue,
) {
    let directory = arguments.get(0);
    if !directory.is_string() {
        if let Some(message) = v8::String::new(scope, "process.chdir expects a string path") {
            scope.throw_exception(v8::Exception::type_error(scope, message));
        }
        return;
    }
    let Some(directory) = directory
        .to_string(scope)
        .map(|value| PathBuf::from(value.to_rust_string_lossy(scope)))
    else {
        if let Some(message) = v8::String::new(scope, "could not read process.chdir path") {
            scope.throw_exception(v8::Exception::error(scope, message));
        }
        return;
    };
    if let Err(error) = std::env::set_current_dir(&directory)
        && let Some(message) = v8::String::new(
            scope,
            &format!("process.chdir failed for {}: {error}", directory.display()),
        )
    {
        scope.throw_exception(v8::Exception::error(scope, message));
    }
}

#[allow(clippy::needless_pass_by_value)]
fn process_identity_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    let operation = arguments
        .data()
        .to_string(scope)
        .map(|value| value.to_rust_string_lossy(scope));
    let Some(operation) = operation else {
        throw_module_error(scope, "process identity operation is missing");
        return;
    };
    if operation == "getgroups" {
        let groups = match node_compat::process::supplementary_group_ids() {
            Ok(groups) => groups,
            Err(error) => {
                throw_module_error(scope, &error.to_string());
                return;
            }
        };
        let Ok(length) = i32::try_from(groups.len()) else {
            throw_module_error(scope, "process.getgroups result exceeds the V8 array limit");
            return;
        };
        let array = v8::Array::new(scope, length);
        for (index, group) in groups.into_iter().enumerate() {
            if !array
                .set_index(
                    scope,
                    index as u32,
                    v8::Number::new(scope, f64::from(group)).into(),
                )
                .unwrap_or(false)
            {
                throw_module_error(scope, "could not populate process.getgroups result");
                return;
            }
        }
        result.set(array.into());
        return;
    }
    let id = match operation.as_str() {
        "getuid" => node_compat::process::user_id(),
        "geteuid" => node_compat::process::effective_user_id(),
        "getgid" => node_compat::process::group_id(),
        "getegid" => node_compat::process::effective_group_id(),
        _ => {
            throw_module_error(scope, "unknown process identity operation");
            return;
        }
    };
    result.set(v8::Number::new(scope, f64::from(id)).into());
}

#[allow(clippy::needless_pass_by_value)]
fn process_cpu_usage_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    let usage = match node_compat::process::cpu_usage() {
        Ok(usage) => usage,
        Err(error) => {
            throw_module_error(scope, &error.to_string());
            return;
        }
    };
    let (mut user, mut system) = (usage.user as f64, usage.system as f64);
    if !arguments.get(0).is_undefined() {
        let Some(previous) = arguments.get(0).to_object(scope) else {
            throw_module_error(scope, "process.cpuUsage expects an object");
            return;
        };
        let Some(user_key) = v8::String::new(scope, "user") else {
            throw_module_error(scope, "could not allocate process.cpuUsage user key");
            return;
        };
        let Some(system_key) = v8::String::new(scope, "system") else {
            throw_module_error(scope, "could not allocate process.cpuUsage system key");
            return;
        };
        let previous_user = previous
            .get(scope, user_key.into())
            .and_then(|value| value.number_value(scope));
        let previous_system = previous
            .get(scope, system_key.into())
            .and_then(|value| value.number_value(scope));
        let (Some(previous_user), Some(previous_system)) = (previous_user, previous_system) else {
            throw_module_error(
                scope,
                "process.cpuUsage previous value needs numeric user and system properties",
            );
            return;
        };
        if !previous_user.is_finite() || !previous_system.is_finite() {
            throw_module_error(scope, "process.cpuUsage previous values must be finite");
            return;
        }
        user -= previous_user;
        system -= previous_system;
    }
    let object = v8::Object::new(scope);
    for (name, value) in [("user", user), ("system", system)] {
        let Some(name) = v8::String::new(scope, name) else {
            throw_module_error(scope, "could not allocate process.cpuUsage result key");
            return;
        };
        if !object
            .set(scope, name.into(), v8::Number::new(scope, value).into())
            .unwrap_or(false)
        {
            throw_module_error(scope, "could not create process.cpuUsage result");
            return;
        }
    }
    result.set(object.into());
}

#[allow(clippy::needless_pass_by_value)]
fn process_memory_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    let operation = arguments
        .data()
        .to_string(scope)
        .map(|value| value.to_rust_string_lossy(scope));
    let Some(operation) = operation else {
        throw_module_error(scope, "process memory operation is missing");
        return;
    };
    let memory = match operation.as_str() {
        "availableMemory" => node_compat::process::available_memory(),
        "constrainedMemory" => node_compat::process::constrained_memory(),
        _ => {
            throw_module_error(scope, "unknown process memory operation");
            return;
        }
    };
    result.set(v8::Number::new(scope, memory as f64).into());
}

#[allow(clippy::needless_pass_by_value)]
fn process_memory_usage_callback(
    scope: &mut v8::PinScope,
    mut arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    // SAFETY: V8 invokes this callback while the isolate that owns the callback is entered.
    let statistics = unsafe { arguments.get_isolate() }.get_heap_statistics();
    let object = v8::Object::new(scope);
    let properties = [
        ("rss", node_compat::process::resident_set_size()),
        ("heapTotal", statistics.total_heap_size() as u64),
        ("heapUsed", statistics.used_heap_size() as u64),
        ("external", statistics.external_memory() as u64),
        ("arrayBuffers", 0),
    ];
    for (name, value) in properties {
        let Some(name) = v8::String::new(scope, name) else {
            throw_module_error(scope, "could not allocate process.memoryUsage result key");
            return;
        };
        if !object
            .set(
                scope,
                name.into(),
                v8::Number::new(scope, value as f64).into(),
            )
            .unwrap_or(false)
        {
            throw_module_error(scope, "could not create process.memoryUsage result");
            return;
        }
    }
    let rss = v8::Function::builder(process_memory_usage_rss_callback).build(scope);
    let Some(rss) = rss else {
        throw_module_error(scope, "could not create process.memoryUsage.rss");
        return;
    };
    let Some(rss_name) = v8::String::new(scope, "rss") else {
        throw_module_error(scope, "could not allocate process.memoryUsage.rss key");
        return;
    };
    if !object
        .set(scope, rss_name.into(), rss.into())
        .unwrap_or(false)
    {
        throw_module_error(scope, "could not install process.memoryUsage.rss");
        return;
    }
    result.set(object.into());
}

#[allow(clippy::needless_pass_by_value)]
fn process_memory_usage_rss_callback(
    scope: &mut v8::PinScope,
    _arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    result.set(v8::Number::new(scope, node_compat::process::resident_set_size() as f64).into());
}

#[allow(clippy::needless_pass_by_value)]
fn process_active_resources_callback(
    scope: &mut v8::PinScope,
    _arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    let resources = crate::node_timers::active_resource_types(scope);
    let Ok(length) = i32::try_from(resources.len()) else {
        throw_module_error(scope, "too many active process resources");
        return;
    };
    let array = v8::Array::new(scope, length);
    for (index, resource) in resources.into_iter().enumerate() {
        let Ok(index) = u32::try_from(index) else {
            throw_module_error(scope, "too many active process resources");
            return;
        };
        let Some(resource) = v8::String::new(scope, resource) else {
            throw_module_error(scope, "could not allocate process resource type");
            return;
        };
        if !array
            .set_index(scope, index, resource.into())
            .unwrap_or(false)
        {
            throw_module_error(scope, "could not create process resource list");
            return;
        }
    }
    result.set(array.into());
}

#[cfg(all(unix, not(target_os = "android")))]
#[allow(clippy::needless_pass_by_value)]
fn process_resource_usage_callback(
    scope: &mut v8::PinScope,
    _arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    let usage = match node_compat::process::resource_usage() {
        Ok(usage) => usage,
        Err(error) => {
            throw_module_error(scope, &error.to_string());
            return;
        }
    };
    let properties = [
        ("userCPUTime", usage.user_cpu_time),
        ("systemCPUTime", usage.system_cpu_time),
        ("maxRSS", usage.max_rss),
        ("sharedMemorySize", usage.shared_memory_size),
        ("unsharedDataSize", usage.unshared_data_size),
        ("unsharedStackSize", usage.unshared_stack_size),
        ("minorPageFault", usage.minor_page_fault),
        ("majorPageFault", usage.major_page_fault),
        ("swappedOut", usage.swapped_out),
        ("fsRead", usage.fs_read),
        ("fsWrite", usage.fs_write),
        ("ipcSent", usage.ipc_sent),
        ("ipcReceived", usage.ipc_received),
        ("signalsCount", usage.signals_count),
        ("voluntaryContextSwitches", usage.voluntary_context_switches),
        (
            "involuntaryContextSwitches",
            usage.involuntary_context_switches,
        ),
    ];
    let object = v8::Object::new(scope);
    for (name, value) in properties {
        let Some(name) = v8::String::new(scope, name) else {
            throw_module_error(scope, "could not allocate process.resourceUsage property");
            return;
        };
        if !object
            .set(
                scope,
                name.into(),
                v8::Number::new(scope, value as f64).into(),
            )
            .unwrap_or(false)
        {
            throw_module_error(scope, "could not create process.resourceUsage result");
            return;
        }
    }
    result.set(object.into());
}

#[allow(clippy::needless_pass_by_value)]
fn process_uptime_callback(
    scope: &mut v8::PinScope,
    _arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    let elapsed = PROCESS_START.get_or_init(Instant::now).elapsed();
    result.set(v8::Number::new(scope, elapsed.as_secs_f64()).into());
}

#[allow(clippy::needless_pass_by_value)]
fn process_hrtime_bigint_callback(
    scope: &mut v8::PinScope,
    _arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    let elapsed = PROCESS_START.get_or_init(Instant::now).elapsed();
    let nanoseconds = u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX);
    result.set(v8::BigInt::new_from_u64(scope, nanoseconds).into());
}

#[allow(clippy::needless_pass_by_value)]
fn process_hrtime_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    let elapsed = PROCESS_START.get_or_init(Instant::now).elapsed();
    let mut total_nanoseconds = i128::try_from(elapsed.as_nanos()).unwrap_or(i128::MAX);
    if !arguments.get(0).is_undefined() {
        let Ok(previous) = v8::Local::<v8::Array>::try_from(arguments.get(0)) else {
            throw_module_error(
                scope,
                "process.hrtime expects a [seconds, nanoseconds] tuple",
            );
            return;
        };
        let Some(seconds) = previous
            .get_index(scope, 0)
            .and_then(|value| value.number_value(scope))
        else {
            throw_module_error(scope, "process.hrtime expects numeric tuple values");
            return;
        };
        let Some(nanoseconds) = previous
            .get_index(scope, 1)
            .and_then(|value| value.number_value(scope))
        else {
            throw_module_error(scope, "process.hrtime expects numeric tuple values");
            return;
        };
        if !seconds.is_finite() || !nanoseconds.is_finite() {
            throw_module_error(scope, "process.hrtime expects finite tuple values");
            return;
        }
        let previous_nanoseconds = (seconds.trunc() as i128)
            .saturating_mul(1_000_000_000)
            .saturating_add(nanoseconds.trunc() as i128);
        total_nanoseconds = total_nanoseconds.saturating_sub(previous_nanoseconds);
    }
    let seconds = total_nanoseconds.div_euclid(1_000_000_000);
    let nanoseconds = total_nanoseconds.rem_euclid(1_000_000_000);
    let values = v8::Array::new(scope, 2);
    let seconds = v8::Number::new(scope, seconds as f64);
    let nanoseconds = v8::Number::new(scope, nanoseconds as f64);
    if !values.set_index(scope, 0, seconds.into()).unwrap_or(false)
        || !values
            .set_index(scope, 1, nanoseconds.into())
            .unwrap_or(false)
    {
        throw_module_error(scope, "could not create process.hrtime tuple");
        return;
    }
    result.set(values.into());
}

#[allow(clippy::needless_pass_by_value)]
fn node_path_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    let (operation, first_argument) = if arguments.data().is_string() {
        let Some(operation) = arguments
            .data()
            .to_string(scope)
            .map(|value| value.to_rust_string_lossy(scope))
        else {
            throw_module_error(scope, "node:path operation is missing");
            return;
        };
        (operation, 0)
    } else {
        let Some(operation) = arguments
            .get(0)
            .to_string(scope)
            .map(|value| value.to_rust_string_lossy(scope))
        else {
            throw_module_error(scope, "node:path operation is missing");
            return;
        };
        (operation, 1)
    };
    let strings = (first_argument..arguments.length())
        .map(|index| {
            arguments
                .get(index)
                .to_string(scope)
                .map(|value| value.to_rust_string_lossy(scope))
        })
        .collect::<Option<Vec<_>>>();
    let Some(strings) = strings else {
        throw_module_error(scope, "node:path arguments must be string-convertible");
        return;
    };
    let first = strings.first().map_or("", String::as_str);
    let output = match operation.as_str() {
        "join" => Some(node_compat::path::join(strings.iter().map(String::as_str))),
        "normalize" => Some(node_compat::path::normalize(first)),
        "basename" => Some(node_compat::path::basename(
            first,
            strings.get(1).map(String::as_str),
        )),
        "dirname" => Some(node_compat::path::dirname(first)),
        "extname" => Some(node_compat::path::extname(first)),
        "isAbsolute" => {
            result.set(v8::Boolean::new(scope, node_compat::path::is_absolute(first)).into());
            return;
        }
        "resolve" => match std::env::current_dir() {
            Ok(cwd) => Some(
                node_compat::path::resolve(&cwd, strings.iter().map(String::as_str))
                    .to_string_lossy()
                    .into_owned(),
            ),
            Err(error) => {
                throw_module_error(scope, &error.to_string());
                return;
            }
        },
        "relative" => match node_compat::path::relative(
            std::path::Path::new(first),
            std::path::Path::new(strings.get(1).map_or("", String::as_str)),
        ) {
            Ok(path) => Some(path.to_string_lossy().into_owned()),
            Err(error) => {
                throw_module_error(scope, &error.to_string());
                return;
            }
        },
        "parse" => {
            let parsed = node_compat::path::parse(first);
            let object = v8::Object::new(scope);
            for (key, value) in [
                ("root", parsed.root),
                ("dir", parsed.dir),
                ("base", parsed.base),
                ("ext", parsed.ext),
                ("name", parsed.name),
            ] {
                if let (Some(key), Some(value)) =
                    (v8::String::new(scope, key), v8::String::new(scope, &value))
                {
                    let _ = object.set(scope, key.into(), value.into());
                }
            }
            result.set(object.into());
            return;
        }
        "format" => {
            let Some(object) = arguments.get(first_argument).to_object(scope) else {
                throw_module_error(scope, "node:path.format expects an object");
                return;
            };
            let get = |scope: &mut v8::PinScope, key: &str| {
                let key = v8::String::new(scope, key)?;
                object
                    .get(scope, key.into())?
                    .to_string(scope)
                    .map(|value| value.to_rust_string_lossy(scope))
            };
            let parsed = node_compat::path::ParsedPath {
                root: get(scope, "root").unwrap_or_default(),
                dir: get(scope, "dir").unwrap_or_default(),
                base: get(scope, "base").unwrap_or_default(),
                ext: get(scope, "ext").unwrap_or_default(),
                name: get(scope, "name").unwrap_or_default(),
            };
            Some(node_compat::path::format(&parsed))
        }
        _ => {
            throw_module_error(scope, "unknown node:path operation");
            return;
        }
    };
    if let Some(output) = output
        && let Some(value) = v8::String::new(scope, &output)
    {
        result.set(value.into());
    }
}

#[allow(clippy::needless_pass_by_value)]
fn node_os_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    let operation = if arguments.data().is_string() {
        arguments
            .data()
            .to_string(scope)
            .map(|value| value.to_rust_string_lossy(scope))
    } else {
        arguments
            .get(0)
            .to_string(scope)
            .map(|value| value.to_rust_string_lossy(scope))
    };
    let Some(operation) = operation else {
        throw_module_error(scope, "node:os operation is missing");
        return;
    };
    if operation == "loadavg" {
        let averages = node_compat::os::load_average();
        let array = v8::Array::new(scope, 3);
        for (index, average) in averages.into_iter().enumerate() {
            if !array
                .set_index(scope, index as u32, v8::Number::new(scope, average).into())
                .unwrap_or(false)
            {
                throw_module_error(scope, "could not create os.loadavg result");
                return;
            }
        }
        result.set(array.into());
        return;
    }
    if operation == "freemem" {
        result.set(v8::Number::new(scope, node_compat::os::free_memory() as f64).into());
        return;
    }
    if operation == "totalmem" {
        result.set(v8::Number::new(scope, node_compat::os::total_memory() as f64).into());
        return;
    }
    if operation == "uptime" {
        result.set(v8::Number::new(scope, node_compat::os::system_uptime() as f64).into());
        return;
    }
    if operation == "userInfo" {
        let info = match node_compat::os::user_info() {
            Ok(info) => info,
            Err(error) => {
                throw_module_error(scope, &error.to_string());
                return;
            }
        };
        let Some(username) = v8::String::new(scope, &info.username) else {
            throw_module_error(scope, "could not allocate os.userInfo username");
            return;
        };
        let Some(home_directory) = v8::String::new(scope, &info.home_directory.to_string_lossy())
        else {
            throw_module_error(scope, "could not allocate os.userInfo home directory");
            return;
        };
        let shell: v8::Local<v8::Value> = match info.shell.as_deref() {
            Some(shell) => match v8::String::new(scope, shell) {
                Some(shell) => shell.into(),
                None => {
                    throw_module_error(scope, "could not allocate os.userInfo shell");
                    return;
                }
            },
            None => v8::null(scope).into(),
        };
        let properties: [(&str, v8::Local<v8::Value>); 5] = [
            ("uid", v8::Number::new(scope, info.uid as f64).into()),
            ("gid", v8::Number::new(scope, info.gid as f64).into()),
            ("username", username.into()),
            ("homedir", home_directory.into()),
            ("shell", shell),
        ];
        let object = v8::Object::new(scope);
        for (name, value) in properties {
            let Some(name) = v8::String::new(scope, name) else {
                throw_module_error(scope, "could not allocate os.userInfo property name");
                return;
            };
            if !object.set(scope, name.into(), value).unwrap_or(false) {
                throw_module_error(scope, "could not create os.userInfo result");
                return;
            }
        }
        result.set(object.into());
        return;
    }
    let string = match operation.as_str() {
        "platform" => Some(node_compat::os::platform().to_owned()),
        "arch" => Some(node_compat::os::architecture().to_owned()),
        "machine" => match node_compat::os::machine_type() {
            Ok(machine) => Some(machine),
            Err(error) => {
                throw_module_error(scope, &error.to_string());
                return;
            }
        },
        "hostname" => match node_compat::os::host_name() {
            Ok(hostname) => Some(hostname),
            Err(error) => {
                throw_module_error(scope, &error.to_string());
                return;
            }
        },
        "type" => match node_compat::os::system_type() {
            Ok(system_type) => Some(system_type),
            Err(error) => {
                throw_module_error(scope, &error.to_string());
                return;
            }
        },
        "release" => match node_compat::os::system_release() {
            Ok(release) => Some(release),
            Err(error) => {
                throw_module_error(scope, &error.to_string());
                return;
            }
        },
        "version" => match node_compat::os::system_version() {
            Ok(version) => Some(version),
            Err(error) => {
                throw_module_error(scope, &error.to_string());
                return;
            }
        },
        "endianness" => Some(node_compat::os::endianness().to_owned()),
        "EOL" => Some(node_compat::os::end_of_line().to_owned()),
        "devNull" => Some(node_compat::os::null_device().to_owned()),
        "tmpdir" => Some(
            node_compat::os::temporary_directory()
                .to_string_lossy()
                .into_owned(),
        ),
        "homedir" => match node_compat::os::home_directory() {
            Some(path) => Some(path.to_string_lossy().into_owned()),
            None => {
                if let Some(message) = v8::String::new(
                    scope,
                    "could not determine the current user's home directory",
                ) {
                    scope.throw_exception(v8::Exception::error(scope, message));
                }
                return;
            }
        },
        "availableParallelism" => match node_compat::os::available_parallelism() {
            Ok(count) => {
                result.set(v8::Number::new(scope, count as f64).into());
                return;
            }
            Err(error) => {
                throw_module_error(scope, &error.to_string());
                return;
            }
        },
        _ => {
            throw_module_error(scope, "unknown node:os operation");
            return;
        }
    };
    if let Some(value) = string.and_then(|value| v8::String::new(scope, &value)) {
        result.set(value.into());
    }
}

fn execute_commonjs_graph<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    state_pointer: *mut RefCell<CommonJsExecution<'_>>,
    root: ModuleSource,
) -> Result<String, RuntimeError> {
    execute_commonjs_module(scope, state_pointer, root)?;
    Ok(String::new())
}

fn execute_commonjs_module<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    state_pointer: *mut RefCell<CommonJsExecution<'_>>,
    module_source: ModuleSource,
) -> Result<v8::Local<'s, v8::Value>, RuntimeError> {
    v8::tc_scope!(let try_catch, scope);
    // SAFETY: this pointer belongs to the outer execute_commonjs call, which
    // keeps the state alive until all nested require calls have returned.
    let state: &RefCell<CommonJsExecution<'_>> = unsafe { &*state_pointer };
    if let Some(module) = state.borrow().modules.get(&module_source.path) {
        let module = v8::Local::new(try_catch, module);
        return commonjs_exports(try_catch, module).ok_or_else(|| {
            RuntimeError::Engine("cached CommonJS module has no exports".to_owned())
        });
    }

    let module = v8::Object::new(try_catch);
    let exports = v8::Object::new(try_catch);
    set_object_property(try_catch, module, "exports", exports.into())?;
    let filename = module_source.path.to_string_lossy().into_owned();
    set_object_string(try_catch, module, "filename", &filename, "module.filename")?;
    let loaded_flag = v8::Boolean::new(try_catch, false);
    set_object_property(try_catch, module, "loaded", loaded_flag.into())?;
    let require_data = v8::String::new(try_catch, &module_source.path.to_string_lossy())
        .ok_or_else(|| RuntimeError::Engine("could not allocate require referrer".to_owned()))?;
    let require = v8::Function::builder(commonjs_require_callback)
        .data(require_data.into())
        .build(try_catch)
        .ok_or_else(|| RuntimeError::Engine("could not create CommonJS require".to_owned()))?;
    attach_require_resolve(try_catch, require, &module_source.path)?;

    let wrapper_source = format!(
        "(function (exports, require, module, __filename, __dirname) {{\n{}\n}})",
        module_source.source
    );
    let wrapper_source = v8::String::new(try_catch, &wrapper_source)
        .ok_or_else(|| RuntimeError::Engine("could not allocate CommonJS source".to_owned()))?;
    let script = v8::Script::compile(try_catch, wrapper_source, None).ok_or_else(|| {
        try_catch
            .exception()
            .and_then(|exception| exception.to_string(try_catch))
            .map(|exception| RuntimeError::Engine(exception.to_rust_string_lossy(try_catch)))
            .unwrap_or_else(|| RuntimeError::Engine("CommonJS compilation failed".to_owned()))
    })?;
    let wrapper = script
        .run(try_catch)
        .and_then(|value| value.try_cast::<v8::Function>().ok())
        .ok_or_else(|| RuntimeError::Engine("could not create CommonJS wrapper".to_owned()))?;
    let filename = v8_string(try_catch, &filename, "CommonJS filename")?;
    let dirname = module_source
        .path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_string_lossy();
    let dirname = v8_string(try_catch, &dirname, "CommonJS dirname")?;
    let arguments: [v8::Local<v8::Value>; 5] = [
        exports.into(),
        require.into(),
        module.into(),
        filename.into(),
        dirname.into(),
    ];
    state.borrow_mut().modules.insert(
        module_source.path.clone(),
        v8::Global::new(try_catch, module),
    );
    let context = try_catch.get_current_context();
    let previous_referrer = context.get_embedder_data(try_catch, COMMONJS_REFERRER_EMBEDDER_SLOT);
    let referrer_value = v8_string(
        try_catch,
        &module_source.path.to_string_lossy(),
        "CommonJS referrer",
    )?;
    context.set_embedder_data(COMMONJS_REFERRER_EMBEDDER_SLOT, referrer_value.into());
    let call_result = wrapper.call(try_catch, v8::undefined(try_catch).into(), &arguments);
    if let Some(previous_referrer) = previous_referrer {
        context.set_embedder_data(COMMONJS_REFERRER_EMBEDDER_SLOT, previous_referrer);
    } else {
        context.set_embedder_data(
            COMMONJS_REFERRER_EMBEDDER_SLOT,
            v8::undefined(try_catch).into(),
        );
    }
    if call_result.is_none() {
        state.borrow_mut().modules.remove(&module_source.path);
        let exception = try_catch
            .exception()
            .and_then(|exception| exception.to_string(try_catch))
            .map(|exception| exception.to_rust_string_lossy(try_catch))
            .unwrap_or_else(|| "CommonJS module execution failed".to_owned());
        return Err(RuntimeError::Engine(exception));
    }
    let loaded_flag = v8::Boolean::new(try_catch, true);
    set_object_property(try_catch, module, "loaded", loaded_flag.into())?;
    commonjs_exports(try_catch, module)
        .ok_or_else(|| RuntimeError::Engine("CommonJS module has no exports".to_owned()))
}

fn commonjs_exports<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    module: v8::Local<'s, v8::Object>,
) -> Option<v8::Local<'s, v8::Value>> {
    let key = v8::String::new(scope, "exports")?;
    module.get(scope, key.into())
}

#[allow(clippy::needless_pass_by_value)]
fn esm_commonjs_import_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    if current_execution_kind(scope) != MODULE_EXECUTION_KIND_ESM {
        throw_module_error(scope, "ESM/CommonJS loader is outside an ESM graph");
        return;
    }
    let context = scope.get_current_context();
    let Some(external) = context
        .get_embedder_data(scope, MODULE_LOADER_EMBEDDER_SLOT)
        .and_then(|value| value.try_cast::<v8::External>().ok())
    else {
        throw_module_error(scope, "ESM/CommonJS loader state is unavailable");
        return;
    };
    let state_pointer = external.value().cast::<RefCell<ModuleExecution<'static>>>();
    let Some(path) = arguments
        .get(0)
        .to_string(scope)
        .map(|value| PathBuf::from(value.to_rust_string_lossy(scope)))
    else {
        throw_module_error(scope, "CommonJS module identity is unavailable");
        return;
    };
    // SAFETY: ESM execution keeps this state installed until the full module
    // graph has finished evaluating.
    let state = unsafe { &*state_pointer };
    let source = state.borrow().commonjs_sources.get(&path).cloned();
    let Some(source) = source else {
        throw_module_error(scope, "CommonJS source is unavailable");
        return;
    };
    match execute_commonjs_for_esm(scope, state_pointer, source) {
        Ok(exports) => result.set(exports),
        Err(error) => throw_module_error(scope, &error.to_string()),
    }
}

fn execute_commonjs_for_esm<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    state_pointer: *mut RefCell<ModuleExecution<'_>>,
    source: ModuleSource,
) -> Result<v8::Local<'s, v8::Value>, RuntimeError> {
    v8::tc_scope!(let try_catch, scope);
    // SAFETY: the module graph owns this state for the whole evaluation phase.
    let state = unsafe { &*state_pointer };
    if let Some(module) = state.borrow().commonjs_modules.get(&source.path) {
        let module = v8::Local::new(try_catch, module);
        return commonjs_exports(try_catch, module).ok_or_else(|| {
            RuntimeError::Engine("cached CommonJS module has no exports".to_owned())
        });
    }

    let module = v8::Object::new(try_catch);
    let exports = v8::Object::new(try_catch);
    set_object_property(try_catch, module, "exports", exports.into())?;
    let filename = source.path.to_string_lossy().into_owned();
    set_object_string(try_catch, module, "filename", &filename, "module.filename")?;
    let unloaded = v8::Boolean::new(try_catch, false);
    set_object_property(try_catch, module, "loaded", unloaded.into())?;
    let require_data = v8::String::new(try_catch, &filename)
        .ok_or_else(|| RuntimeError::Engine("could not allocate require referrer".to_owned()))?;
    let require = v8::Function::builder(esm_commonjs_require_callback)
        .data(require_data.into())
        .build(try_catch)
        .ok_or_else(|| RuntimeError::Engine("could not create CommonJS require".to_owned()))?;
    attach_require_resolve(try_catch, require, &source.path)?;
    let wrapper_source = format!(
        "(function (exports, require, module, __filename, __dirname) {{\n{}\n}})",
        source.source
    );
    let wrapper_source = v8::String::new(try_catch, &wrapper_source)
        .ok_or_else(|| RuntimeError::Engine("could not allocate CommonJS source".to_owned()))?;
    let script = v8::Script::compile(try_catch, wrapper_source, None).ok_or_else(|| {
        try_catch
            .exception()
            .and_then(|exception| exception.to_string(try_catch))
            .map(|exception| RuntimeError::Engine(exception.to_rust_string_lossy(try_catch)))
            .unwrap_or_else(|| RuntimeError::Engine("CommonJS compilation failed".to_owned()))
    })?;
    let wrapper = script
        .run(try_catch)
        .and_then(|value| value.try_cast::<v8::Function>().ok())
        .ok_or_else(|| RuntimeError::Engine("could not create CommonJS wrapper".to_owned()))?;
    let filename_value = v8_string(try_catch, &filename, "CommonJS filename")?;
    let dirname = source
        .path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_string_lossy();
    let dirname = v8_string(try_catch, &dirname, "CommonJS dirname")?;
    let arguments: [v8::Local<v8::Value>; 5] = [
        exports.into(),
        require.into(),
        module.into(),
        filename_value.into(),
        dirname.into(),
    ];
    state
        .borrow_mut()
        .commonjs_modules
        .insert(source.path.clone(), v8::Global::new(try_catch, module));
    if wrapper
        .call(try_catch, v8::undefined(try_catch).into(), &arguments)
        .is_none()
    {
        state.borrow_mut().commonjs_modules.remove(&source.path);
        let exception = try_catch
            .exception()
            .and_then(|exception| exception.to_string(try_catch))
            .map(|exception| exception.to_rust_string_lossy(try_catch))
            .unwrap_or_else(|| "CommonJS module execution failed".to_owned());
        return Err(RuntimeError::Engine(exception));
    }
    let loaded = v8::Boolean::new(try_catch, true);
    set_object_property(try_catch, module, "loaded", loaded.into())?;
    commonjs_exports(try_catch, module)
        .ok_or_else(|| RuntimeError::Engine("CommonJS module has no exports".to_owned()))
}

#[allow(clippy::needless_pass_by_value)]
fn module_find_package_json_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    if current_execution_kind(scope) != MODULE_EXECUTION_KIND_ESM
        && current_execution_kind(scope) != MODULE_EXECUTION_KIND_COMMONJS
    {
        throw_module_error(
            scope,
            "module.findPackageJSON requires an active module graph",
        );
        return;
    }
    let Some(specifier) = arguments
        .get(0)
        .to_string(scope)
        .map(|value| value.to_rust_string_lossy(scope))
    else {
        throw_module_error(scope, "module.findPackageJSON expects a specifier");
        return;
    };
    let specifier = if specifier.starts_with("file:") {
        match node_compat::url::parse(&specifier, None)
            .map_err(|error| error.to_string())
            .and_then(|url| {
                node_compat::url::file_url_to_path(&url).map_err(|error| error.to_string())
            }) {
            Ok(path) => path.to_string_lossy().into_owned(),
            Err(error) => {
                throw_module_error(scope, &error);
                return;
            }
        }
    } else {
        specifier
    };
    let base_value = arguments.get(1);
    let base = if base_value.is_undefined() || base_value.is_null() {
        None
    } else {
        let Some(value) = base_value.to_string(scope) else {
            throw_module_error(
                scope,
                "module.findPackageJSON expects a path or file URL base",
            );
            return;
        };
        let value = value.to_rust_string_lossy(scope);
        let path = if value.starts_with("file:") {
            match node_compat::url::parse(&value, None)
                .map_err(|error| error.to_string())
                .and_then(|url| {
                    node_compat::url::file_url_to_path(&url).map_err(|error| error.to_string())
                }) {
                Ok(path) => path,
                Err(error) => {
                    throw_module_error(scope, &error);
                    return;
                }
            }
        } else {
            PathBuf::from(value)
        };
        if !path.is_absolute() {
            throw_module_error(scope, "module.findPackageJSON base must be absolute");
            return;
        }
        Some(path)
    };
    let context = scope.get_current_context();
    let Some(external) = context
        .get_embedder_data(scope, MODULE_LOADER_EMBEDDER_SLOT)
        .and_then(|value| v8::Local::<v8::External>::try_from(value).ok())
    else {
        throw_module_error(scope, "module.findPackageJSON has no active module loader");
        return;
    };
    let state_pointer = external.value().cast::<c_void>();
    let kind = current_execution_kind(scope);
    // SAFETY: execution installs this pointer for the duration of synchronous
    // module execution and clears it before dropping the corresponding state.
    let lookup = unsafe {
        if kind == MODULE_EXECUTION_KIND_COMMONJS {
            let state = &*(state_pointer.cast::<RefCell<CommonJsExecution<'_>>>());
            let mut state = state.borrow_mut();
            state.loader.find_package_json(base.as_deref(), &specifier)
        } else {
            let state = &*(state_pointer.cast::<RefCell<ModuleExecution<'_>>>());
            let mut state = state.borrow_mut();
            state.loader.find_package_json(base.as_deref(), &specifier)
        }
    };
    match lookup {
        Ok(Some(path)) => {
            if let Some(path) = v8::String::new(scope, &path.to_string_lossy()) {
                result.set(path.into());
            } else {
                throw_module_error(scope, "could not allocate package manifest path");
            }
        }
        Ok(None) => result.set(v8::undefined(scope).into()),
        Err(error) => throw_module_error(scope, &error),
    }
}

#[allow(clippy::needless_pass_by_value)]
fn module_create_require_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    let kind = current_execution_kind(scope);
    if kind != MODULE_EXECUTION_KIND_ESM && kind != MODULE_EXECUTION_KIND_COMMONJS {
        throw_module_error(
            scope,
            "module.createRequire requires an active module graph",
        );
        return;
    }
    let Some(target) = arguments
        .get(0)
        .to_string(scope)
        .map(|value| value.to_rust_string_lossy(scope))
    else {
        throw_module_error(scope, "module.createRequire expects a filename or file URL");
        return;
    };
    let path = if target.starts_with("file:") {
        match node_compat::url::parse(&target, None)
            .map_err(|error| error.to_string())
            .and_then(|url| {
                node_compat::url::file_url_to_path(&url).map_err(|error| error.to_string())
            }) {
            Ok(path) => path,
            Err(error) => {
                throw_module_error(scope, &error);
                return;
            }
        }
    } else {
        PathBuf::from(target)
    };
    if !path.is_absolute() {
        throw_module_error(scope, "module.createRequire expects an absolute path");
        return;
    }
    let Some(referrer) = v8::String::new(scope, &path.to_string_lossy()) else {
        throw_module_error(scope, "could not allocate module.createRequire referrer");
        return;
    };
    let require = if kind == MODULE_EXECUTION_KIND_ESM {
        v8::Function::builder(esm_commonjs_require_callback)
            .data(referrer.into())
            .build(scope)
    } else {
        v8::Function::builder(commonjs_require_callback)
            .data(referrer.into())
            .build(scope)
    };
    match require {
        Some(require) => {
            if let Err(error) = attach_require_resolve(scope, require, &path) {
                throw_module_error(scope, &error.to_string());
                return;
            }
            result.set(require.into());
        }
        None => throw_module_error(scope, "could not create require function"),
    }
}

fn attach_require_resolve(
    scope: &mut v8::PinScope,
    require: v8::Local<v8::Function>,
    referrer: &Path,
) -> Result<(), RuntimeError> {
    let data = v8_string(
        scope,
        &referrer.to_string_lossy(),
        "require.resolve referrer",
    )?;
    let resolve = v8::Function::builder(require_resolve_callback)
        .data(data.into())
        .build(scope)
        .ok_or_else(|| RuntimeError::Engine("could not create require.resolve".to_owned()))?;
    set_object_property(scope, require.into(), "resolve", resolve.into())
}

#[allow(clippy::needless_pass_by_value)]
fn require_resolve_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    let Some(referrer) = arguments
        .data()
        .to_string(scope)
        .map(|value| PathBuf::from(value.to_rust_string_lossy(scope)))
    else {
        throw_module_error(scope, "require.resolve referrer is unavailable");
        return;
    };
    let Some(specifier) = arguments
        .get(0)
        .to_string(scope)
        .map(|value| value.to_rust_string_lossy(scope))
    else {
        throw_module_error(scope, "require.resolve expects a module specifier");
        return;
    };
    let context = scope.get_current_context();
    let resolved = match current_execution_kind(scope) {
        MODULE_EXECUTION_KIND_COMMONJS => {
            let Some(pointer) = context
                .get_embedder_data(scope, MODULE_LOADER_EMBEDDER_SLOT)
                .and_then(|value| value.try_cast::<v8::External>().ok())
                .map(|external| {
                    external
                        .value()
                        .cast::<RefCell<CommonJsExecution<'static>>>()
                })
                .filter(|pointer| !pointer.is_null())
            else {
                throw_module_error(scope, "CommonJS loader state is unavailable");
                return;
            };
            // SAFETY: the CommonJS graph owns this state while the callback runs.
            let state: &RefCell<CommonJsExecution<'_>> = unsafe { &*pointer };
            state
                .borrow_mut()
                .loader
                .resolve_for_require(&referrer, &specifier)
        }
        MODULE_EXECUTION_KIND_ESM => {
            let Some(pointer) = context
                .get_embedder_data(scope, MODULE_LOADER_EMBEDDER_SLOT)
                .and_then(|value| value.try_cast::<v8::External>().ok())
                .map(|external| external.value().cast::<RefCell<ModuleExecution<'static>>>())
                .filter(|pointer| !pointer.is_null())
            else {
                throw_module_error(scope, "ESM loader state is unavailable");
                return;
            };
            // SAFETY: the active ESM graph owns this loader for the callback.
            let state: &RefCell<ModuleExecution<'_>> = unsafe { &*pointer };
            state
                .borrow_mut()
                .loader
                .resolve_for_require(&referrer, &specifier)
        }
        _ => {
            throw_module_error(scope, "require.resolve is outside an active module graph");
            return;
        }
    };
    match resolved {
        Ok(path) => {
            let identity = path.to_string_lossy();
            let resolved = if let Some(builtin) = identity.strip_prefix("builtin:///node:") {
                if specifier.starts_with("node:") {
                    format!("node:{builtin}")
                } else {
                    builtin.to_owned()
                }
            } else {
                identity.into_owned()
            };
            if let Some(value) = v8::String::new(scope, &resolved) {
                result.set(value.into());
            } else {
                throw_module_error(scope, "could not allocate resolved module path");
            }
        }
        Err(error) => throw_module_error(scope, &error),
    }
}

#[allow(clippy::needless_pass_by_value)]
fn module_is_builtin_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    let Some(name) = arguments
        .get(0)
        .to_string(scope)
        .map(|value| value.to_rust_string_lossy(scope))
    else {
        result.set(v8::Boolean::new(scope, false).into());
        return;
    };
    let name = name.strip_prefix("node:").unwrap_or(&name);
    let is_builtin = SUPPORTED_NODE_BUILTINS.contains(&name);
    result.set(v8::Boolean::new(scope, is_builtin).into());
}

#[allow(clippy::needless_pass_by_value)]
fn esm_commonjs_require_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    if current_execution_kind(scope) != MODULE_EXECUTION_KIND_ESM {
        throw_module_error(scope, "CommonJS require is outside an ESM graph");
        return;
    }
    let context = scope.get_current_context();
    let Some(external) = context
        .get_embedder_data(scope, MODULE_LOADER_EMBEDDER_SLOT)
        .and_then(|value| value.try_cast::<v8::External>().ok())
    else {
        throw_module_error(scope, "CommonJS require state is unavailable");
        return;
    };
    let pointer = external.value().cast::<RefCell<ModuleExecution<'static>>>();
    let Some(referrer) = arguments
        .data()
        .to_string(scope)
        .map(|value| PathBuf::from(value.to_rust_string_lossy(scope)))
    else {
        throw_module_error(scope, "CommonJS require referrer is unavailable");
        return;
    };
    let Some(specifier) = arguments
        .get(0)
        .to_string(scope)
        .map(|value| value.to_rust_string_lossy(scope))
    else {
        throw_module_error(scope, "require expects a module specifier");
        return;
    };
    match require_commonjs_from_esm(scope, pointer, &referrer, &specifier) {
        Ok(exports) => result.set(exports),
        Err(error) => throw_module_error(scope, &error),
    }
}

fn require_commonjs_from_esm<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    state_pointer: *mut RefCell<ModuleExecution<'_>>,
    referrer: &std::path::Path,
    specifier: &str,
) -> Result<v8::Local<'s, v8::Value>, String> {
    let builtin = match specifier {
        "module" | "node:module" => Some("module"),
        "path" | "node:path" => Some("path"),
        "os" | "node:os" => Some("os"),
        "process" | "node:process" => Some("process"),
        "fs" | "node:fs" => Some("fs"),
        "fs/promises" | "node:fs/promises" => Some("fs/promises"),
        "events" | "node:events" => Some("events"),
        "assert" | "node:assert" => Some("assert"),
        "assert/strict" | "node:assert/strict" => Some("assert/strict"),
        "util" | "node:util" => Some("util"),
        "url" | "node:url" => Some("url"),
        "crypto" | "node:crypto" => Some("crypto"),
        "buffer" | "node:buffer" => Some("buffer"),
        "timers" | "node:timers" => Some("timers"),
        "timers/promises" | "node:timers/promises" => Some("timers/promises"),
        _ => None,
    };
    if let Some(name) = builtin {
        return create_commonjs_builtin_exports(scope, name);
    }
    if specifier.starts_with("node:") {
        return Err(format!(
            "CommonJS built-in module is not supported: {specifier}"
        ));
    }
    // SAFETY: the module graph owns this state for the whole evaluation phase.
    let state = unsafe { &*state_pointer };
    let loaded = state
        .borrow_mut()
        .loader
        .load_for_require(referrer, specifier)
        .map_err(|error| {
            format!(
                "cannot require {specifier:?} from {}: {error}",
                referrer.display()
            )
        })?;
    match loaded.format {
        ModuleFormat::CommonJs => execute_commonjs_for_esm(scope, state_pointer, loaded)
            .map_err(|error| error.to_string()),
        ModuleFormat::Esm => {
            let path = loaded.path.clone();
            execute_module_graph(scope, state_pointer, loaded, false)
                .map_err(|error| error.to_string())?;
            let state = unsafe { &*state_pointer };
            state
                .borrow()
                .modules
                .get(&path)
                .map(|module| v8::Local::new(scope, module).get_module_namespace())
                .ok_or_else(|| "required ESM module is absent from its graph cache".to_owned())
        }
    }
}

fn require_commonjs_builtin<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    state_pointer: *mut RefCell<CommonJsExecution<'_>>,
    name: &str,
) -> Result<v8::Local<'s, v8::Value>, String> {
    let identity = PathBuf::from(format!("builtin:///node:{name}"));
    // SAFETY: the execution state remains alive until the synchronous require
    // graph has unwound.
    let state: &RefCell<CommonJsExecution<'_>> = unsafe { &*state_pointer };
    if let Some(module) = state.borrow().modules.get(&identity) {
        let module = v8::Local::new(scope, module);
        return commonjs_exports(scope, module)
            .ok_or_else(|| format!("cached builtin node:{name} has no exports"));
    }
    let exports = create_commonjs_builtin_exports(scope, name)?;
    let module = v8::Object::new(scope);
    set_object_property(scope, module, "exports", exports).map_err(|error| error.to_string())?;
    state
        .borrow_mut()
        .modules
        .insert(identity, v8::Global::new(scope, module));
    Ok(exports)
}

fn create_commonjs_builtin_exports<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    name: &str,
) -> Result<v8::Local<'s, v8::Value>, String> {
    let exports = v8::Object::new(scope);
    match name {
        "module" => {
            let global = scope.get_current_context().global(scope);
            let name = v8::String::new(scope, "__pneModuleApi")
                .ok_or_else(|| "could not allocate node:module API name".to_owned())?;
            return global
                .get(scope, name.into())
                .and_then(|value| value.to_object(scope))
                .map(Into::into)
                .ok_or_else(|| "node:module API is unavailable".to_owned());
        }
        "process" => {
            let global = scope.get_current_context().global(scope);
            let name = v8::String::new(scope, "process")
                .ok_or_else(|| "could not allocate process export name".to_owned())?;
            return global
                .get(scope, name.into())
                .ok_or_else(|| "global process object is unavailable".to_owned());
        }
        "events" => return crate::node_events::commonjs_exports(scope),
        "assert" => return crate::node_assert::commonjs_exports(scope, false),
        "assert/strict" => return crate::node_assert::commonjs_exports(scope, true),
        "util" => return crate::node_util::commonjs_exports(scope).map(Into::into),
        "buffer" => return crate::node_buffer::commonjs_exports(scope).map(Into::into),
        "timers" => return crate::node_timers::commonjs_exports(scope).map(Into::into),
        "timers/promises" => return crate::node_timers::promises_exports(scope).map(Into::into),
        "fs" => return crate::node_fs::create_commonjs_exports(scope).map(Into::into),
        "fs/promises" => return crate::node_fs_promises::commonjs_exports(scope).map(Into::into),
        "url" => return crate::node_url::create_commonjs_exports(scope).map(Into::into),
        "crypto" => return crate::node_crypto::commonjs_exports(scope).map(Into::into),
        "path" => {
            let separator = if cfg!(windows) { "\\" } else { "/" };
            let delimiter = if cfg!(windows) { ";" } else { ":" };
            set_object_string(scope, exports, "sep", separator, "path.sep")
                .map_err(|error| error.to_string())?;
            set_object_string(scope, exports, "delimiter", delimiter, "path.delimiter")
                .map_err(|error| error.to_string())?;
            for operation in [
                "join",
                "normalize",
                "basename",
                "dirname",
                "extname",
                "isAbsolute",
                "resolve",
                "relative",
                "parse",
                "format",
            ] {
                let operation_name = v8::String::new(scope, operation)
                    .ok_or_else(|| "could not allocate path operation".to_owned())?;
                let function = v8::Function::builder(node_path_callback)
                    .data(operation_name.into())
                    .build(scope)
                    .ok_or_else(|| format!("could not create path.{operation}"))?;
                set_object_property(scope, exports, operation, function.into())
                    .map_err(|error| error.to_string())?;
            }
        }
        "os" => {
            set_object_string(
                scope,
                exports,
                "EOL",
                node_compat::os::end_of_line(),
                "os.EOL",
            )
            .map_err(|error| error.to_string())?;
            set_object_string(
                scope,
                exports,
                "devNull",
                node_compat::os::null_device(),
                "os.devNull",
            )
            .map_err(|error| error.to_string())?;
            for operation in [
                "platform",
                "arch",
                "machine",
                "hostname",
                "type",
                "release",
                "version",
                "endianness",
                "tmpdir",
                "homedir",
                "availableParallelism",
                "loadavg",
                "freemem",
                "totalmem",
                "uptime",
                "userInfo",
            ] {
                let operation_name = v8::String::new(scope, operation)
                    .ok_or_else(|| "could not allocate os operation".to_owned())?;
                let function = v8::Function::builder(node_os_callback)
                    .data(operation_name.into())
                    .build(scope)
                    .ok_or_else(|| format!("could not create os.{operation}"))?;
                set_object_property(scope, exports, operation, function.into())
                    .map_err(|error| error.to_string())?;
            }
        }
        _ => return Err(format!("CommonJS built-in module is not supported: {name}")),
    }
    Ok(exports.into())
}

#[allow(clippy::needless_pass_by_value)]
fn commonjs_require_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    if current_execution_kind(scope) != MODULE_EXECUTION_KIND_COMMONJS {
        throw_module_error(scope, "CommonJS require is outside a CommonJS graph");
        return;
    }
    let context = scope.get_current_context();
    let Some(external) = context
        .get_embedder_data(scope, MODULE_LOADER_EMBEDDER_SLOT)
        .and_then(|value| value.try_cast::<v8::External>().ok())
    else {
        throw_module_error(scope, "CommonJS require state is unavailable");
        return;
    };
    let state_pointer = external
        .value()
        .cast::<RefCell<CommonJsExecution<'static>>>();
    if state_pointer.is_null() {
        throw_module_error(scope, "CommonJS require state is unavailable");
        return;
    }
    let Some(referrer) = arguments
        .data()
        .to_string(scope)
        .map(|value| std::path::PathBuf::from(value.to_rust_string_lossy(scope)))
    else {
        throw_module_error(scope, "CommonJS require referrer is unavailable");
        return;
    };
    let Some(specifier) = arguments
        .get(0)
        .to_string(scope)
        .map(|value| value.to_rust_string_lossy(scope))
    else {
        throw_module_error(scope, "require expects a module specifier");
        return;
    };
    match require_commonjs(scope, state_pointer, &referrer, &specifier) {
        Ok(exports) => result.set(exports),
        Err(error) => throw_module_error(scope, &error),
    }
}

fn require_commonjs<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    state_pointer: *mut RefCell<CommonJsExecution<'_>>,
    referrer: &std::path::Path,
    specifier: &str,
) -> Result<v8::Local<'s, v8::Value>, String> {
    let builtin_name = match specifier {
        "module" | "node:module" => Some("module"),
        "path" | "node:path" => Some("path"),
        "os" | "node:os" => Some("os"),
        "process" | "node:process" => Some("process"),
        "fs" | "node:fs" => Some("fs"),
        "fs/promises" | "node:fs/promises" => Some("fs/promises"),
        "events" | "node:events" => Some("events"),
        "assert" | "node:assert" => Some("assert"),
        "assert/strict" | "node:assert/strict" => Some("assert/strict"),
        "util" | "node:util" => Some("util"),
        "url" | "node:url" => Some("url"),
        "crypto" | "node:crypto" => Some("crypto"),
        "buffer" | "node:buffer" => Some("buffer"),
        "timers" | "node:timers" => Some("timers"),
        "timers/promises" | "node:timers/promises" => Some("timers/promises"),
        _ => None,
    };
    if let Some(name) = builtin_name {
        return require_commonjs_builtin(scope, state_pointer, name);
    }
    if specifier.starts_with("node:") {
        return Err(format!(
            "CommonJS built-in module is not supported: {specifier}"
        ));
    }
    // SAFETY: state_pointer is retained by execute_commonjs until the full
    // synchronous require tree has completed.
    let state = unsafe { &*state_pointer };
    let loaded = state
        .borrow_mut()
        .loader
        .load_for_require(referrer, specifier)
        .map_err(|error| {
            format!(
                "cannot load {specifier:?} from {}: {error}",
                referrer.display()
            )
        })?;
    match loaded.format {
        ModuleFormat::CommonJs => {
            execute_commonjs_module(scope, state_pointer, loaded).map_err(|error| error.to_string())
        }
        ModuleFormat::Esm => require_esm_from_commonjs(scope, state_pointer, loaded),
    }
}

fn require_esm_from_commonjs<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    commonjs_pointer: *mut RefCell<CommonJsExecution<'_>>,
    root: ModuleSource,
) -> Result<v8::Local<'s, v8::Value>, String> {
    if root.format != ModuleFormat::Esm {
        return Err(format!("expected ESM module at {}", root.path.display()));
    }
    // SAFETY: the CommonJS graph retains this state until every synchronous
    // require call has returned.
    let commonjs_state = unsafe { &*commonjs_pointer };
    if let Some(module) = commonjs_state.borrow().esm_modules.get(&root.path) {
        let module = v8::Local::new(scope, module);
        if module.get_status() == v8::ModuleStatus::Evaluated {
            return Ok(module.get_module_namespace());
        }
        if module.get_status() == v8::ModuleStatus::Errored {
            let exception = module
                .get_exception()
                .to_string(scope)
                .map(|value| value.to_rust_string_lossy(scope))
                .unwrap_or_else(|| "ESM module evaluation failed".to_owned());
            return Err(exception);
        }
        return Err(format!(
            "ESM module is already being evaluated: {}",
            root.path.display()
        ));
    }

    let context = scope.get_current_context();
    let previous_kind = current_execution_kind(scope);
    let previous_embedder = context
        .get_embedder_data(scope, MODULE_LOADER_EMBEDDER_SLOT)
        .ok_or_else(|| "CommonJS loader state is unavailable".to_owned())?;
    let (loader_pointer, modules, commonjs_modules, commonjs_sources) = {
        let mut state = commonjs_state.borrow_mut();
        (
            &mut *state.loader as *mut dyn ModuleLoader,
            std::mem::take(&mut state.esm_modules),
            std::mem::take(&mut state.modules),
            std::mem::take(&mut state.commonjs_sources),
        )
    };
    // SAFETY: the outer CommonJS state keeps its loader alive, and no active
    // borrow of that state is held while the nested ESM graph runs.
    let loader = unsafe { &mut *loader_pointer };
    let nested_state = Box::new(RefCell::new(ModuleExecution {
        loader,
        main_module: None,
        modules,
        paths_by_script_id: HashMap::new(),
        commonjs_sources,
        commonjs_modules,
    }));
    let nested_pointer = Box::into_raw(nested_state);
    let external = v8::External::new(scope, nested_pointer.cast::<c_void>());
    context.set_embedder_data(MODULE_LOADER_EMBEDDER_SLOT, external.into());
    set_execution_kind(scope, context, MODULE_EXECUTION_KIND_ESM);
    let evaluation = execute_module_graph(scope, nested_pointer, root.clone(), false);
    context.set_embedder_data(MODULE_LOADER_EMBEDDER_SLOT, previous_embedder);
    set_execution_kind(scope, context, previous_kind);

    let namespace = if let Err(error) = evaluation {
        Err(error.to_string())
    } else {
        // SAFETY: nested_pointer remains allocated until after the namespace is
        // fetched and the module caches have been restored below.
        let nested = unsafe { &*nested_pointer };
        nested
            .borrow()
            .modules
            .get(&root.path)
            .map(|module| v8::Local::new(scope, module).get_module_namespace())
            .ok_or_else(|| "required ESM module is absent from its graph cache".to_owned())
    };
    // SAFETY: nested execution has returned and the context no longer points
    // to this temporary state.
    let nested_state = unsafe { Box::from_raw(nested_pointer) };
    let (modules, commonjs_modules, commonjs_sources) = {
        let mut nested = nested_state.borrow_mut();
        (
            std::mem::take(&mut nested.modules),
            std::mem::take(&mut nested.commonjs_modules),
            std::mem::take(&mut nested.commonjs_sources),
        )
    };
    {
        let mut state = commonjs_state.borrow_mut();
        state.esm_modules = modules;
        state.modules = commonjs_modules;
        state.commonjs_sources = commonjs_sources;
    }
    namespace
}

fn execute_module_graph<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    state_pointer: *mut RefCell<ModuleExecution<'_>>,
    root: ModuleSource,
    allow_top_level_await: bool,
) -> Result<String, RuntimeError> {
    v8::tc_scope!(let try_catch, scope);
    // The state pointer remains live until module evaluation returns. V8 calls
    // the resolver synchronously from instantiate_module only.
    let state: &RefCell<ModuleExecution<'_>> = unsafe { &*state_pointer };
    let root_module = compile_and_cache_module(try_catch, &mut state.borrow_mut(), root)?;
    match root_module.get_status() {
        v8::ModuleStatus::Uninstantiated => {
            if root_module.instantiate_module(try_catch, resolve_module_callback) != Some(true) {
                let exception = try_catch
                    .exception()
                    .and_then(|exception| exception.to_string(try_catch))
                    .map(|exception| exception.to_rust_string_lossy(try_catch))
                    .unwrap_or_else(|| "module instantiation failed".to_owned());
                return Err(RuntimeError::Engine(exception));
            }
        }
        v8::ModuleStatus::Instantiated => {}
        v8::ModuleStatus::Evaluated => return Ok(String::new()),
        v8::ModuleStatus::Errored => {
            let exception = root_module
                .get_exception()
                .to_string(try_catch)
                .map(|exception| exception.to_rust_string_lossy(try_catch))
                .unwrap_or_else(|| "module evaluation failed".to_owned());
            return Err(RuntimeError::Engine(exception));
        }
        v8::ModuleStatus::Instantiating | v8::ModuleStatus::Evaluating => {
            return Err(RuntimeError::Engine(
                "module is already being instantiated or evaluated".to_owned(),
            ));
        }
    }
    let is_async = root_module.is_graph_async();
    if is_async && !allow_top_level_await {
        return Err(RuntimeError::Engine(
            "require() cannot load an ESM graph with top-level await".to_owned(),
        ));
    }
    let Some(evaluation) = root_module.evaluate(try_catch) else {
        let exception = try_catch
            .exception()
            .and_then(|exception| exception.to_string(try_catch))
            .map(|exception| exception.to_rust_string_lossy(try_catch))
            .unwrap_or_else(|| "module evaluation failed".to_owned());
        return Err(RuntimeError::Engine(exception));
    };
    if is_async {
        let Ok(promise) = v8::Local::<v8::Promise>::try_from(evaluation) else {
            return Err(RuntimeError::Engine(
                "asynchronous module evaluation did not return a promise".to_owned(),
            ));
        };
        if promise.state() == v8::PromiseState::Pending {
            let Some(timer_registry) = crate::node_timers::active_registry(try_catch) else {
                return Err(RuntimeError::Engine(
                    "top-level await is pending without an active host event loop".to_owned(),
                ));
            };
            crate::node_timers::run_pending(try_catch, timer_registry)?;
        }
        match promise.state() {
            v8::PromiseState::Fulfilled => {}
            v8::PromiseState::Rejected => {
                let exception = promise
                    .result(try_catch)
                    .to_string(try_catch)
                    .map(|value| value.to_rust_string_lossy(try_catch))
                    .unwrap_or_else(|| "top-level await rejected".to_owned());
                return Err(RuntimeError::Engine(exception));
            }
            v8::PromiseState::Pending => {
                return Err(RuntimeError::Engine(
                    "top-level await remains pending after host timers completed".to_owned(),
                ));
            }
        }
    }
    Ok(String::new())
}

fn dynamic_import_callback<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    _host_defined_options: v8::Local<'s, v8::Data>,
    resource_name: v8::Local<'s, v8::Value>,
    specifier: v8::Local<'s, v8::String>,
    import_attributes: v8::Local<'s, v8::FixedArray>,
) -> Option<v8::Local<'s, v8::Promise>> {
    let (promise, resolve, reject) = create_dynamic_import_capability(scope)?;
    let context = scope.get_current_context();
    let execution_kind = current_execution_kind(scope);
    if execution_kind != MODULE_EXECUTION_KIND_ESM
        && execution_kind != MODULE_EXECUTION_KIND_COMMONJS
    {
        reject_dynamic_import(
            scope,
            reject,
            "dynamic import requires an active module graph",
        );
        return Some(promise);
    }
    let Some(pointer) = context
        .get_embedder_data(scope, MODULE_LOADER_EMBEDDER_SLOT)
        .and_then(|value| value.try_cast::<v8::External>().ok())
        .map(|external| external.value().cast::<RefCell<ModuleExecution<'static>>>())
        .filter(|pointer| !pointer.is_null())
    else {
        reject_dynamic_import(scope, reject, "dynamic import loader state is unavailable");
        return Some(promise);
    };
    let Some(referrer) = resource_name
        .to_string(scope)
        .map(|value| PathBuf::from(value.to_rust_string_lossy(scope)))
    else {
        reject_dynamic_import(scope, reject, "dynamic import referrer is invalid");
        return Some(promise);
    };
    let specifier = specifier.to_rust_string_lossy(scope);
    let mut attributes = Vec::with_capacity(import_attributes.length() / 2);
    if !import_attributes.length().is_multiple_of(2) {
        reject_dynamic_import(scope, reject, "malformed dynamic import attributes");
        return Some(promise);
    }
    for index in (0..import_attributes.length()).step_by(2) {
        let Some(key) = import_attributes
            .get(scope, index)
            .and_then(|value| value.try_cast::<v8::String>().ok())
            .map(|value| value.to_rust_string_lossy(scope))
        else {
            reject_dynamic_import(
                scope,
                reject,
                "dynamic import attribute key is not a string",
            );
            return Some(promise);
        };
        let Some(value) = import_attributes
            .get(scope, index + 1)
            .and_then(|value| value.try_cast::<v8::String>().ok())
            .map(|value| value.to_rust_string_lossy(scope))
        else {
            reject_dynamic_import(
                scope,
                reject,
                "dynamic import attribute value is not a string",
            );
            return Some(promise);
        };
        attributes.push((key, value));
    }
    if execution_kind == MODULE_EXECUTION_KIND_COMMONJS {
        let Some(pointer) = context
            .get_embedder_data(scope, MODULE_LOADER_EMBEDDER_SLOT)
            .and_then(|value| value.try_cast::<v8::External>().ok())
            .map(|external| {
                external
                    .value()
                    .cast::<RefCell<CommonJsExecution<'static>>>()
            })
            .filter(|pointer| !pointer.is_null())
        else {
            reject_dynamic_import(scope, reject, "CommonJS loader state is unavailable");
            return Some(promise);
        };
        let Some(referrer) = context
            .get_embedder_data(scope, COMMONJS_REFERRER_EMBEDDER_SLOT)
            .and_then(|value| value.to_string(scope))
            .map(|value| PathBuf::from(value.to_rust_string_lossy(scope)))
        else {
            reject_dynamic_import(
                scope,
                reject,
                "CommonJS dynamic import referrer is unavailable",
            );
            return Some(promise);
        };
        // The temporary ESM graph shares the CommonJS caches and synchronously
        // pumps top-level await through the host event loop before resolving.
        match dynamic_import_from_commonjs(scope, pointer, &referrer, &specifier, &attributes) {
            Ok(namespace) => {
                let _ = resolve.call(scope, v8::undefined(scope).into(), &[namespace]);
            }
            Err(error) => reject_dynamic_import(scope, reject, &error),
        }
        return Some(promise);
    }
    // SAFETY: ESM execution installs this graph state until the host callback
    // and all synchronous module instantiation callbacks have returned.
    let state: &RefCell<ModuleExecution<'_>> = unsafe { &*pointer };
    let loaded = match state.borrow_mut().loader.load_for_import_with_attributes(
        &referrer,
        &specifier,
        &attributes,
    ) {
        Ok(source) => source,
        Err(error) => {
            reject_dynamic_import(
                scope,
                reject,
                &format!("cannot load {specifier:?}: {error}"),
            );
            return Some(promise);
        }
    };
    let module = match compile_and_cache_module(scope, &mut state.borrow_mut(), loaded) {
        Ok(module) => module,
        Err(error) => {
            reject_dynamic_import(scope, reject, &error.to_string());
            return Some(promise);
        }
    };
    if module.get_status() == v8::ModuleStatus::Uninstantiated
        && module.instantiate_module(scope, resolve_module_callback) != Some(true)
    {
        reject_dynamic_import(scope, reject, "dynamic module instantiation failed");
        return Some(promise);
    }
    if module.get_status() == v8::ModuleStatus::Errored {
        let exception = module.get_exception();
        let _ = reject.call(scope, v8::undefined(scope).into(), &[exception]);
        return Some(promise);
    }
    let namespace = module.get_module_namespace();
    let Some(evaluation) = module.evaluate(scope) else {
        reject_dynamic_import(scope, reject, "dynamic module evaluation failed");
        return Some(promise);
    };
    if let Ok(evaluation) = v8::Local::<v8::Promise>::try_from(evaluation) {
        match evaluation.state() {
            v8::PromiseState::Fulfilled => {
                let _ = resolve.call(scope, v8::undefined(scope).into(), &[namespace]);
            }
            v8::PromiseState::Rejected => {
                let error = evaluation.result(scope);
                let _ = reject.call(scope, v8::undefined(scope).into(), &[error]);
            }
            v8::PromiseState::Pending => {
                let data = v8::Object::new(scope);
                let resolve_key = v8::String::new(scope, "resolve")?;
                let reject_key = v8::String::new(scope, "reject")?;
                let namespace_key = v8::String::new(scope, "namespace")?;
                if !data
                    .set(scope, resolve_key.into(), resolve.into())
                    .unwrap_or(false)
                    || !data
                        .set(scope, reject_key.into(), reject.into())
                        .unwrap_or(false)
                    || !data
                        .set(scope, namespace_key.into(), namespace)
                        .unwrap_or(false)
                {
                    reject_dynamic_import(scope, reject, "could not retain dynamic import state");
                    return Some(promise);
                }
                let on_fulfilled = v8::Function::builder(dynamic_import_fulfilled)
                    .data(data.into())
                    .build(scope)?;
                let on_rejected = v8::Function::builder(dynamic_import_rejected)
                    .data(data.into())
                    .build(scope)?;
                if evaluation.then2(scope, on_fulfilled, on_rejected).is_none() {
                    reject_dynamic_import(
                        scope,
                        reject,
                        "could not observe dynamic module evaluation",
                    );
                }
            }
        }
    } else {
        let _ = resolve.call(scope, v8::undefined(scope).into(), &[namespace]);
    }
    Some(promise)
}

fn dynamic_import_from_commonjs<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    commonjs_pointer: *mut RefCell<CommonJsExecution<'_>>,
    referrer: &std::path::Path,
    specifier: &str,
    attributes: &[(String, String)],
) -> Result<v8::Local<'s, v8::Value>, String> {
    // SAFETY: the active CommonJS execution owns this state for the callback.
    let commonjs_state = unsafe { &*commonjs_pointer };
    let root = commonjs_state
        .borrow_mut()
        .loader
        .load_for_import_with_attributes(referrer, specifier, attributes)
        .map_err(|error| format!("cannot load {specifier:?}: {error}"))?;
    if root.format != ModuleFormat::Esm {
        return Err(format!(
            "dynamic import expected ESM at {}",
            root.path.display()
        ));
    }
    let context = scope.get_current_context();
    let previous_kind = current_execution_kind(scope);
    let previous_embedder = context
        .get_embedder_data(scope, MODULE_LOADER_EMBEDDER_SLOT)
        .ok_or_else(|| "CommonJS loader state is unavailable".to_owned())?;
    let (loader_pointer, modules, commonjs_modules, commonjs_sources) = {
        let mut state = commonjs_state.borrow_mut();
        (
            &mut *state.loader as *mut dyn ModuleLoader,
            std::mem::take(&mut state.esm_modules),
            std::mem::take(&mut state.modules),
            std::mem::take(&mut state.commonjs_sources),
        )
    };
    // SAFETY: the outer state keeps the loader alive; its RefCell is not borrowed.
    let loader = unsafe { &mut *loader_pointer };
    let nested_state = Box::new(RefCell::new(ModuleExecution {
        loader,
        main_module: None,
        modules,
        paths_by_script_id: HashMap::new(),
        commonjs_sources,
        commonjs_modules,
    }));
    let nested_pointer = Box::into_raw(nested_state);
    let external = v8::External::new(scope, nested_pointer.cast::<c_void>());
    context.set_embedder_data(MODULE_LOADER_EMBEDDER_SLOT, external.into());
    set_execution_kind(scope, context, MODULE_EXECUTION_KIND_ESM);
    let evaluation = execute_module_graph(scope, nested_pointer, root.clone(), true);
    context.set_embedder_data(MODULE_LOADER_EMBEDDER_SLOT, previous_embedder);
    set_execution_kind(scope, context, previous_kind);
    let namespace = if let Err(error) = evaluation {
        Err(error.to_string())
    } else {
        // SAFETY: temporary graph remains alive until namespace extraction.
        unsafe { &*nested_pointer }
            .borrow()
            .modules
            .get(&root.path)
            .map(|module| v8::Local::new(scope, module).get_module_namespace())
            .ok_or_else(|| "dynamic ESM module is absent from its graph cache".to_owned())
    };
    // SAFETY: execution returned and the context no longer points at this state.
    let nested_state = unsafe { Box::from_raw(nested_pointer) };
    let (modules, commonjs_modules, commonjs_sources) = {
        let mut nested = nested_state.borrow_mut();
        (
            std::mem::take(&mut nested.modules),
            std::mem::take(&mut nested.commonjs_modules),
            std::mem::take(&mut nested.commonjs_sources),
        )
    };
    let mut state = commonjs_state.borrow_mut();
    state.esm_modules = modules;
    state.modules = commonjs_modules;
    state.commonjs_sources = commonjs_sources;
    namespace
}

unsafe extern "C" fn initialize_import_meta_callback(
    context: v8::Local<v8::Context>,
    module: v8::Local<v8::Module>,
    meta: v8::Local<v8::Object>,
) {
    v8::callback_scope!(unsafe scope, context);
    let Some(script_id) = module.script_id() else {
        return;
    };
    let Some(pointer) = context
        .get_embedder_data(scope, MODULE_LOADER_EMBEDDER_SLOT)
        .and_then(|value| value.try_cast::<v8::External>().ok())
        .map(|external| external.value().cast::<RefCell<ModuleExecution<'static>>>())
        .filter(|pointer| !pointer.is_null())
    else {
        return;
    };
    // SAFETY: module metadata is initialized while its graph's loader state is
    // installed in the context and remains alive for this callback.
    let state: &RefCell<ModuleExecution<'_>> = unsafe { &*pointer };
    let Some(path) = state.borrow().paths_by_script_id.get(&script_id).cloned() else {
        return;
    };
    let is_main = state.borrow().main_module.as_ref() == Some(&path);
    let local_file = !path.to_string_lossy().starts_with("builtin:");
    let url = if local_file {
        match node_compat::url::path_to_file_url(&path) {
            Ok(url) => url.into(),
            Err(_) => return,
        }
    } else {
        path.to_string_lossy().into_owned()
    };
    let mut properties = vec![("url", url)];
    if local_file {
        properties.push(("filename", path.to_string_lossy().into_owned()));
        let dirname = path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_string_lossy()
            .into_owned();
        properties.push(("dirname", dirname));
    }
    for (name, value) in properties {
        let Some(key) = v8::String::new(scope, name) else {
            return;
        };
        let Some(value) = v8::String::new(scope, &value) else {
            return;
        };
        let _ = meta.create_data_property(scope, key.into(), value.into());
    }
    let referrer = v8::String::new(scope, &path.to_string_lossy());
    if let Some(referrer) = referrer
        && let Some(resolve) = v8::Function::builder(import_meta_resolve_callback)
            .data(referrer.into())
            .build(scope)
        && let Some(key) = v8::String::new(scope, "resolve")
    {
        let _ = meta.create_data_property(scope, key.into(), resolve.into());
    }
    if let Some(key) = v8::String::new(scope, "main") {
        let value = v8::Boolean::new(scope, is_main);
        let _ = meta.create_data_property(scope, key.into(), value.into());
    }
}

#[allow(clippy::needless_pass_by_value)]
fn import_meta_resolve_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    mut result: v8::ReturnValue,
) {
    let Some(referrer) = arguments
        .data()
        .to_string(scope)
        .map(|value| PathBuf::from(value.to_rust_string_lossy(scope)))
    else {
        throw_module_error(scope, "import.meta.resolve has no module referrer");
        return;
    };
    let Some(specifier) = arguments
        .get(0)
        .to_string(scope)
        .map(|value| value.to_rust_string_lossy(scope))
    else {
        throw_module_error(scope, "import.meta.resolve expects a module specifier");
        return;
    };
    let context = scope.get_current_context();
    if current_execution_kind(scope) != MODULE_EXECUTION_KIND_ESM {
        throw_module_error(
            scope,
            "import.meta.resolve is outside an active module graph",
        );
        return;
    }
    let Some(pointer) = context
        .get_embedder_data(scope, MODULE_LOADER_EMBEDDER_SLOT)
        .and_then(|value| value.try_cast::<v8::External>().ok())
        .map(|external| external.value().cast::<RefCell<ModuleExecution<'static>>>())
        .filter(|pointer| !pointer.is_null())
    else {
        throw_module_error(scope, "module loader state is unavailable");
        return;
    };
    // SAFETY: the active graph retains its loader while module JavaScript runs.
    let state: &RefCell<ModuleExecution<'_>> = unsafe { &*pointer };
    let resolved = match state
        .borrow_mut()
        .loader
        .resolve_for_import(&referrer, &specifier)
    {
        Ok(path) => {
            let identity = path.to_string_lossy();
            if let Some(builtin) = identity.strip_prefix("builtin:///") {
                builtin.to_owned()
            } else {
                match node_compat::url::path_to_file_url(path) {
                    Ok(url) => url.into(),
                    Err(error) => {
                        throw_module_error(scope, &error.to_string());
                        return;
                    }
                }
            }
        }
        Err(error) => {
            throw_module_error(scope, &error);
            return;
        }
    };
    if let Some(value) = v8::String::new(scope, &resolved) {
        result.set(value.into());
    } else {
        throw_module_error(scope, "could not allocate resolved module URL");
    }
}

fn create_dynamic_import_capability<'s>(
    scope: &mut v8::PinScope<'s, '_>,
) -> Option<(
    v8::Local<'s, v8::Promise>,
    v8::Local<'s, v8::Function>,
    v8::Local<'s, v8::Function>,
)> {
    let global = scope.get_current_context().global(scope);
    let name = v8::String::new(scope, "__pneCreatePromiseCapability")?;
    let factory = global
        .get(scope, name.into())
        .and_then(|value| v8::Local::<v8::Function>::try_from(value).ok())?;
    let capability = factory
        .call(scope, v8::undefined(scope).into(), &[])?
        .to_object(scope)?;
    let promise_key = v8::String::new(scope, "promise")?;
    let resolve_key = v8::String::new(scope, "resolve")?;
    let reject_key = v8::String::new(scope, "reject")?;
    let promise = capability
        .get(scope, promise_key.into())
        .and_then(|value| v8::Local::<v8::Promise>::try_from(value).ok())?;
    let resolve = capability
        .get(scope, resolve_key.into())
        .and_then(|value| v8::Local::<v8::Function>::try_from(value).ok())?;
    let reject = capability
        .get(scope, reject_key.into())
        .and_then(|value| v8::Local::<v8::Function>::try_from(value).ok())?;
    Some((promise, resolve, reject))
}

fn reject_dynamic_import(scope: &mut v8::PinScope, reject: v8::Local<v8::Function>, message: &str) {
    if let Some(message) = v8::String::new(scope, message) {
        let error = v8::Exception::error(scope, message);
        let _ = reject.call(scope, v8::undefined(scope).into(), &[error]);
    }
}

#[allow(clippy::needless_pass_by_value)]
fn dynamic_import_fulfilled(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    _result: v8::ReturnValue,
) {
    let Some(data) = arguments.data().to_object(scope) else {
        return;
    };
    let (Some(resolve_key), Some(namespace_key)) = (
        v8::String::new(scope, "resolve"),
        v8::String::new(scope, "namespace"),
    ) else {
        return;
    };
    let Some(resolve) = data
        .get(scope, resolve_key.into())
        .and_then(|value| v8::Local::<v8::Function>::try_from(value).ok())
    else {
        return;
    };
    let Some(namespace) = data.get(scope, namespace_key.into()) else {
        return;
    };
    let _ = resolve.call(scope, v8::undefined(scope).into(), &[namespace]);
}

#[allow(clippy::needless_pass_by_value)]
fn dynamic_import_rejected(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    _result: v8::ReturnValue,
) {
    let Some(data) = arguments.data().to_object(scope) else {
        return;
    };
    let Some(key) = v8::String::new(scope, "reject") else {
        return;
    };
    let Some(reject) = data
        .get(scope, key.into())
        .and_then(|value| v8::Local::<v8::Function>::try_from(value).ok())
    else {
        return;
    };
    let _ = reject.call(scope, v8::undefined(scope).into(), &[arguments.get(0)]);
}

fn resolve_module_callback<'s>(
    context: v8::Local<'s, v8::Context>,
    specifier: v8::Local<'s, v8::String>,
    attributes: v8::Local<'s, v8::FixedArray>,
    referrer: v8::Local<'s, v8::Module>,
) -> Option<v8::Local<'s, v8::Module>> {
    v8::callback_scope!(unsafe scope, context);
    if current_execution_kind(scope) != MODULE_EXECUTION_KIND_ESM {
        throw_module_error(scope, "ESM resolver is outside an ESM graph");
        return None;
    }
    let Some(external) = context
        .get_embedder_data(scope, MODULE_LOADER_EMBEDDER_SLOT)
        .and_then(|value| value.try_cast::<v8::External>().ok())
    else {
        throw_module_error(scope, "module loader state is unavailable");
        return None;
    };
    let pointer = external.value().cast::<RefCell<ModuleExecution<'static>>>();
    if pointer.is_null() {
        throw_module_error(scope, "module loader state is unavailable");
        return None;
    }

    // SAFETY: execute_module_graph installs this pointer for the synchronous
    // V8 instantiation call and removes it before the state is dropped.
    let state = unsafe { &*pointer };
    let Some(referrer_id) = referrer.script_id() else {
        throw_module_error(scope, "module referrer has no script identity");
        return None;
    };
    let specifier = specifier.to_rust_string_lossy(scope);
    let mut import_attributes = Vec::with_capacity(attributes.length() / 2);
    if !attributes.length().is_multiple_of(2) {
        throw_module_error(scope, "malformed module import attributes");
        return None;
    }
    for index in (0..attributes.length()).step_by(2) {
        let Some(key) = attributes
            .get(scope, index)
            .and_then(|value| value.try_cast::<v8::String>().ok())
            .map(|value| value.to_rust_string_lossy(scope))
        else {
            throw_module_error(scope, "module import attribute key is not a string");
            return None;
        };
        let Some(value) = attributes
            .get(scope, index + 1)
            .and_then(|value| value.try_cast::<v8::String>().ok())
            .map(|value| value.to_rust_string_lossy(scope))
        else {
            throw_module_error(scope, "module import attribute value is not a string");
            return None;
        };
        import_attributes.push((key, value));
    }
    let referrer_path = state.borrow().paths_by_script_id.get(&referrer_id).cloned();
    let Some(referrer_path) = referrer_path else {
        throw_module_error(scope, "module referrer path is unavailable");
        return None;
    };

    let loaded = match state.borrow_mut().loader.load_for_import_with_attributes(
        &referrer_path,
        &specifier,
        &import_attributes,
    ) {
        Ok(loaded) => loaded,
        Err(error) => {
            throw_module_error(
                scope,
                &format!(
                    "cannot load {specifier:?} from {}: {error}",
                    referrer_path.display()
                ),
            );
            return None;
        }
    };
    match compile_and_cache_module(scope, &mut state.borrow_mut(), loaded) {
        Ok(module) => Some(module),
        Err(error) => {
            throw_module_error(scope, &error.to_string());
            None
        }
    }
}

fn compile_and_cache_module<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    state: &mut ModuleExecution<'_>,
    module_source: ModuleSource,
) -> Result<v8::Local<'s, v8::Module>, RuntimeError> {
    if let Some(module) = state.modules.get(&module_source.path) {
        return Ok(v8::Local::new(scope, module));
    }
    let source = if module_source.format == ModuleFormat::CommonJs {
        state
            .commonjs_sources
            .insert(module_source.path.clone(), module_source.clone());
        let path =
            serde_json::to_string(&module_source.path.to_string_lossy()).map_err(|error| {
                RuntimeError::Engine(format!("could not encode CommonJS path: {error}"))
            })?;
        let mut facade = format!(
            "const __cjsDefault = globalThis.__pneLoadCjs({path});\nexport default __cjsDefault;\n"
        );
        for (index, name) in module_source.named_exports.iter().enumerate() {
            let property = serde_json::to_string(name).map_err(|error| {
                RuntimeError::Engine(format!("could not encode CommonJS export name: {error}"))
            })?;
            facade.push_str(&format!(
                "const __pneCjsNamed{index} = __cjsDefault == null ? undefined : __cjsDefault[{property}];\nexport {{ __pneCjsNamed{index} as {name} }};\n"
            ));
        }
        facade
    } else {
        module_source.source.clone()
    };
    let resource_name = module_source.path.to_string_lossy();
    let resource_name = v8::String::new(scope, &resource_name).ok_or_else(|| {
        RuntimeError::Engine("could not allocate module resource name".to_owned())
    })?;
    let source_text = v8::String::new(scope, &source)
        .ok_or_else(|| RuntimeError::Engine("could not allocate module source".to_owned()))?;
    let origin = v8::ScriptOrigin::new(
        scope,
        resource_name.into(),
        0,
        0,
        false,
        -1,
        None,
        false,
        false,
        true,
        None,
    );
    let mut source = v8::script_compiler::Source::new(source_text, Some(&origin));
    v8::tc_scope!(let try_catch, scope);
    let module = v8::script_compiler::compile_module(try_catch, &mut source).ok_or_else(|| {
        let exception = try_catch
            .exception()
            .and_then(|exception| exception.to_string(try_catch))
            .map(|exception| exception.to_rust_string_lossy(try_catch));
        RuntimeError::Engine(match exception {
            Some(exception) => format!(
                "JavaScript module compilation failed: {}: {exception}",
                module_source.path.display()
            ),
            None => format!(
                "JavaScript module compilation failed: {}",
                module_source.path.display()
            ),
        })
    })?;
    let script_id = module
        .script_id()
        .ok_or_else(|| RuntimeError::Engine("compiled module has no script identity".to_owned()))?;
    state
        .paths_by_script_id
        .insert(script_id, module_source.path.clone());
    state
        .modules
        .insert(module_source.path, v8::Global::new(try_catch, module));
    Ok(module)
}

fn throw_module_error(scope: &mut v8::PinScope, message: &str) {
    if let Some(message) = v8::String::new(scope, message) {
        scope.throw_exception(message.into());
    }
}

fn initialize_platform(workers: usize) -> Result<(), RuntimeError> {
    let thread_pool_size = u32::try_from(workers).map_err(|_| {
        RuntimeError::Engine(format!(
            "V8 worker thread count {workers} exceeds the platform limit"
        ))
    })?;
    let initialized_with = PLATFORM_WORKERS.get_or_init(|| {
        let platform = v8::new_default_platform(thread_pool_size, false).make_shared();
        v8::V8::initialize_platform(platform);
        v8::V8::initialize();
        workers
    });
    if *initialized_with == workers {
        Ok(())
    } else {
        Err(RuntimeError::Engine(format!(
            "V8 platform was initialized with {initialized_with} worker threads, not {workers}"
        )))
    }
}

#[allow(clippy::needless_pass_by_value)]
fn console_log_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    _result: v8::ReturnValue,
) {
    let line = console_line(scope, arguments);
    let _ = writeln!(io::stdout().lock(), "{line}");
}

#[allow(clippy::needless_pass_by_value)]
fn console_error_callback(
    scope: &mut v8::PinScope,
    arguments: v8::FunctionCallbackArguments,
    _result: v8::ReturnValue,
) {
    let line = console_line(scope, arguments);
    let _ = writeln!(io::stderr().lock(), "{line}");
}

fn console_line(scope: &mut v8::PinScope, arguments: v8::FunctionCallbackArguments) -> String {
    let mut line = String::new();
    for index in 0..arguments.length().max(0) {
        if index > 0 {
            line.push(' ');
        }
        let value = arguments.get(index);
        match value.to_string(scope) {
            Some(value) => line.push_str(&value.to_rust_string_lossy(scope)),
            None => line.push_str("<unprintable>"),
        }
    }
    line
}
