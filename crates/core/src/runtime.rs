//! Typestate runtime lifecycle, engine abstraction, and validated context builder.

use std::num::NonZeroUsize;
use std::path::Path;
use thiserror::Error;

use crate::module_graph::{ModuleLoader, ModuleSource};

/// Runtime marker before configuration has been applied.
///
/// # Examples
///
/// Use Runtime::new to construct this marker.
///
/// # Errors
///
/// This marker has no error condition.
///
/// # Panics
///
/// This marker cannot panic.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Uninitialized;

/// Runtime marker after a validated configuration has been applied.
///
/// # Examples
///
/// Runtime::configure creates this state.
///
/// # Errors
///
/// Invalid configuration is rejected before this state is created.
///
/// # Panics
///
/// This marker cannot panic.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Configured {
    config: RuntimeConfig,
}

/// Runtime marker containing an initialized engine backend.
///
/// # Examples
///
/// Runtime::start creates this state.
///
/// # Errors
///
/// Engine initialization errors are returned before this state is created.
///
/// # Panics
///
/// This marker cannot panic.
pub struct Running<E> {
    config: RuntimeConfig,
    engine: E,
}

/// Runtime lifecycle value whose type records its initialization state.
///
/// # Examples
///
/// Runtime::new creates an uninitialized runtime.
///
/// # Errors
///
/// Lifecycle transitions return configuration or engine initialization errors.
///
/// # Panics
///
/// Lifecycle construction does not panic.
pub struct Runtime<S> {
    state: S,
}

impl Runtime<Uninitialized> {
    /// Creates a runtime that has not yet been configured.
    ///
    /// # Examples
    ///
    /// Construct this value before applying runtime configuration.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub const fn new() -> Self {
        Self {
            state: Uninitialized,
        }
    }

    /// Applies a configuration and advances the lifecycle state.
    ///
    /// # Examples
    ///
    /// Pass the default runtime configuration to this method.
    ///
    /// # Errors
    ///
    /// Returns an error when the supplied configuration is invalid.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn configure(
        self,
        config: RuntimeConfig,
    ) -> Result<Runtime<Configured>, RuntimeConfigError> {
        Ok(Runtime {
            state: Configured { config },
        })
    }

    /// Returns the uninitialized lifecycle marker.
    ///
    /// # Examples
    ///
    /// A newly-created runtime reports Uninitialized.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub const fn state(&self) -> Uninitialized {
        self.state
    }
}

impl Default for Runtime<Uninitialized> {
    /// Creates an uninitialized runtime using the standard constructor.
    ///
    /// # Examples
    ///
    /// `Runtime::<Uninitialized>::default()` is ready for configuration.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    fn default() -> Self {
        Self::new()
    }
}

impl Runtime<Configured> {
    /// Initializes a backend and advances the lifecycle to running.
    ///
    /// # Examples
    ///
    /// Provide an EngineBackend implementation to start the runtime.
    ///
    /// # Errors
    ///
    /// Returns an error when the engine backend cannot initialize.
    ///
    /// # Panics
    ///
    /// Backend implementations must not panic.
    pub fn start<E: EngineBackend>(
        self,
        mut engine: E,
    ) -> Result<Runtime<Running<E>>, RuntimeError> {
        engine.initialize(&self.state.config)?;
        Ok(Runtime {
            state: Running {
                config: self.state.config,
                engine,
            },
        })
    }

    /// Returns the configuration held by the configured runtime.
    ///
    /// # Examples
    ///
    /// Read settings after the configure transition.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub const fn config(&self) -> &RuntimeConfig {
        &self.state.config
    }
}

impl<E: EngineBackend> Runtime<Running<E>> {
    /// Executes source through the initialized engine backend.
    ///
    /// # Examples
    ///
    /// Pass source after the runtime has started.
    ///
    /// # Errors
    ///
    /// Returns an error produced by the engine backend.
    ///
    /// # Panics
    ///
    /// Backend implementations must not panic.
    pub fn execute(&mut self, source: &str) -> Result<String, RuntimeError> {
        self.state.engine.execute(source)
    }

    /// Executes script source with a module referrer for dynamic imports.
    ///
    /// Backends that do not provide loader-aware scripts fall back to ordinary
    /// script execution.
    pub fn execute_with_loader(
        &mut self,
        source: &str,
        referrer: &Path,
        loader: &mut dyn ModuleLoader,
    ) -> Result<String, RuntimeError> {
        self.state
            .engine
            .execute_with_loader(source, referrer, loader)
    }

    /// Executes a file as an ECMAScript module and loads its static imports.
    ///
    /// # Errors
    ///
    /// Returns an error when module compilation, resolution, instantiation, or
    /// evaluation fails.
    pub fn execute_module(
        &mut self,
        root: ModuleSource,
        loader: &mut dyn ModuleLoader,
    ) -> Result<String, RuntimeError> {
        self.state.engine.execute_module(root, loader)
    }

    /// Executes a CommonJS entrypoint and synchronously loads its `require` graph.
    ///
    /// # Errors
    ///
    /// Returns an error when compilation, resolution, or evaluation fails.
    pub fn execute_commonjs(
        &mut self,
        root: ModuleSource,
        loader: &mut dyn ModuleLoader,
    ) -> Result<String, RuntimeError> {
        self.state.engine.execute_commonjs(root, loader)
    }

    /// Returns the configuration used to start the runtime.
    ///
    /// # Examples
    ///
    /// Read settings from the running state.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub const fn config(&self) -> &RuntimeConfig {
        &self.state.config
    }

    /// Returns a shared reference to the initialized engine backend.
    ///
    /// # Examples
    ///
    /// Inspect engine state after startup.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub const fn engine(&self) -> &E {
        &self.state.engine
    }

    /// Returns a mutable reference to the initialized engine backend.
    ///
    /// # Examples
    ///
    /// Perform backend-specific inspection after runtime execution.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn engine_mut(&mut self) -> &mut E {
        &mut self.state.engine
    }
}

/// Backend contract implemented by a Rust JavaScript engine binding.
///
/// # Examples
///
/// Implement initialize and execute for a test backend.
///
/// # Errors
///
/// Implementations report initialization or execution failures as RuntimeError.
///
/// # Panics
///
/// Implementations must not panic across the runtime boundary.
pub trait EngineBackend {
    /// Initializes a backend using validated runtime settings.
    ///
    /// # Examples
    ///
    /// See the trait-level example.
    ///
    /// # Errors
    ///
    /// Returns RuntimeError when engine initialization fails.
    ///
    /// # Panics
    ///
    /// Implementations must not panic.
    fn initialize(&mut self, config: &RuntimeConfig) -> Result<(), RuntimeError>;

    /// Executes one source string and returns its result representation.
    ///
    /// # Examples
    ///
    /// See the trait-level example.
    ///
    /// # Errors
    ///
    /// Returns RuntimeError when parsing or execution fails.
    ///
    /// # Panics
    ///
    /// Implementations must not panic.
    fn execute(&mut self, source: &str) -> Result<String, RuntimeError>;

    /// Executes script source with a module referrer for dynamic imports.
    fn execute_with_loader(
        &mut self,
        source: &str,
        _referrer: &Path,
        _loader: &mut dyn ModuleLoader,
    ) -> Result<String, RuntimeError> {
        self.execute(source)
    }

    /// Executes an ECMAScript module graph rooted at `root`.
    ///
    /// # Errors
    ///
    /// Returns RuntimeError when compilation, resolution, instantiation, or
    /// evaluation fails.
    fn execute_module(
        &mut self,
        root: ModuleSource,
        loader: &mut dyn ModuleLoader,
    ) -> Result<String, RuntimeError>;

    /// Executes a CommonJS entrypoint and synchronously loads its `require` graph.
    fn execute_commonjs(
        &mut self,
        root: ModuleSource,
        loader: &mut dyn ModuleLoader,
    ) -> Result<String, RuntimeError>;
}

/// Validated resource limits and worker settings for a runtime.
///
/// # Examples
///
/// Construct settings with RuntimeConfig::new.
///
/// # Errors
///
/// Construction returns RuntimeConfigError when a setting is zero.
///
/// # Panics
///
/// Construction and access never panic.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RuntimeConfig {
    max_heap_bytes: Option<NonZeroUsize>,
    worker_threads: NonZeroUsize,
}

impl RuntimeConfig {
    /// Validates and constructs runtime limits.
    ///
    /// # Examples
    ///
    /// RuntimeConfig::new(1024, 1) creates settings with an explicit heap limit.
    ///
    /// # Errors
    ///
    /// Returns RuntimeConfigError when either value is zero.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn new(max_heap_bytes: usize, worker_threads: usize) -> Result<Self, RuntimeConfigError> {
        let max_heap_bytes =
            NonZeroUsize::new(max_heap_bytes).ok_or(RuntimeConfigError::ZeroHeap)?;
        let worker_threads =
            NonZeroUsize::new(worker_threads).ok_or(RuntimeConfigError::ZeroWorkers)?;
        Ok(Self {
            max_heap_bytes: Some(max_heap_bytes),
            worker_threads,
        })
    }

    fn with_optional_heap(
        max_heap_bytes: Option<usize>,
        worker_threads: usize,
    ) -> Result<Self, RuntimeConfigError> {
        let max_heap_bytes = max_heap_bytes
            .map(|bytes| NonZeroUsize::new(bytes).ok_or(RuntimeConfigError::ZeroHeap))
            .transpose()?;
        let worker_threads =
            NonZeroUsize::new(worker_threads).ok_or(RuntimeConfigError::ZeroWorkers)?;
        Ok(Self {
            max_heap_bytes,
            worker_threads,
        })
    }

    /// Returns the maximum engine heap size in bytes.
    ///
    /// # Examples
    ///
    /// The default builder leaves the heap limit to the engine.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub const fn max_heap_bytes(&self) -> Option<usize> {
        match self.max_heap_bytes {
            Some(limit) => Some(limit.get()),
            None => None,
        }
    }

    /// Returns the validated worker thread count.
    ///
    /// # Examples
    ///
    /// The default builder uses the host's available parallelism.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub const fn worker_threads(&self) -> usize {
        self.worker_threads.get()
    }
}

/// Ergonomic builder for a validated runtime configuration.
///
/// # Examples
///
/// RuntimeBuilder::default().build() uses host worker availability and leaves the heap limit unset.
///
/// # Errors
///
/// Building returns RuntimeConfigError when a configured limit is invalid.
///
/// # Panics
///
/// Builder creation and setters never panic.
#[derive(Clone, Copy, Debug, Default)]
pub struct RuntimeBuilder {
    max_heap_bytes: Option<usize>,
    worker_threads: Option<usize>,
}

impl RuntimeBuilder {
    /// Sets the maximum runtime heap size in bytes.
    ///
    /// # Examples
    ///
    /// RuntimeBuilder::default().max_heap_bytes(1024) sets a custom limit.
    ///
    /// # Errors
    ///
    /// Validation is deferred until build.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub const fn max_heap_bytes(mut self, bytes: usize) -> Self {
        self.max_heap_bytes = Some(bytes);
        self
    }

    /// Sets the runtime worker thread count.
    ///
    /// # Examples
    ///
    /// RuntimeBuilder::default().worker_threads(2) configures two workers.
    ///
    /// # Errors
    ///
    /// Validation is deferred until build.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub const fn worker_threads(mut self, workers: usize) -> Self {
        self.worker_threads = Some(workers);
        self
    }

    /// Builds validated settings.
    ///
    /// # Examples
    ///
    /// RuntimeBuilder::default().build() returns a valid configuration.
    ///
    /// # Errors
    ///
    /// Returns RuntimeConfigError when a configured value is zero.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn build(self) -> Result<RuntimeConfig, RuntimeConfigError> {
        let workers = match self.worker_threads {
            Some(workers) => workers,
            None => std::thread::available_parallelism()
                .map_err(|_| RuntimeConfigError::WorkerCountUnavailable)?
                .get(),
        };
        RuntimeConfig::with_optional_heap(self.max_heap_bytes, workers)
    }

    /// Reports whether the builder's current values can produce a configuration.
    ///
    /// # Examples
    ///
    /// The default builder is configured with valid defaults.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn is_configured(&self) -> bool {
        self.build().is_ok()
    }
}

/// Runtime lifecycle or engine error.
#[derive(Debug, Error)]
pub enum RuntimeError {
    /// Engine initialization or execution failed.
    #[error("runtime engine failure: {0}")]
    Engine(String),
    /// An engine operation was requested before initialization.
    #[error("engine is not initialized")]
    EngineNotInitialized,
}

/// Invalid runtime resource configuration.
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum RuntimeConfigError {
    /// The requested heap size is zero.
    #[error("maximum heap size must be greater than zero")]
    ZeroHeap,
    /// The requested worker count is zero.
    #[error("worker thread count must be greater than zero")]
    ZeroWorkers,
    /// The host could not report its available parallelism.
    #[error(
        "host worker availability could not be determined; configure worker_threads explicitly"
    )]
    WorkerCountUnavailable,
}
