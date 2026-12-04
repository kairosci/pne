//! Criterion benchmarks for V8 runtime creation and JavaScript execution.
//!
//! # Examples
//!
//! Run with `cargo bench -p v8-engine --bench runtime`.
//!
//! # Errors
//!
//! Benchmark setup panics if runtime initialization or execution fails.
//!
//! # Panics
//!
//! Benchmark execution panics when the runtime cannot be initialized.

use std::hint::black_box;
use std::path::Path;

use criterion::{Criterion, criterion_group, criterion_main};
use engine_core::module_graph::{ModuleFormat, ModuleLoader, ModuleSource};
use engine_core::runtime::{Running, Runtime, RuntimeBuilder};
use v8_engine::V8Engine;

fn runtime() -> Runtime<Running<V8Engine>> {
    Runtime::new()
        .configure(RuntimeBuilder::default().build().unwrap_or_else(|error| {
            panic!("build runtime configuration: {error}");
        }))
        .unwrap_or_else(|error| panic!("configure runtime: {error}"))
        .start(V8Engine::default())
        .unwrap_or_else(|error| panic!("initialize V8 runtime: {error}"))
}

fn runtime_benchmarks(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("v8_runtime");
    group.bench_function("instance_initialization", |benchmark| {
        benchmark.iter(|| black_box(runtime()));
    });

    let mut script_runtime = runtime();
    let script = "(() => { let sum = 0; for (let i = 0; i < 1000; i++) sum += i; return sum; })()";
    group.bench_function("script_compile_and_execute_1000_iterations", |benchmark| {
        benchmark.iter(|| {
            black_box(
                script_runtime
                    .execute(black_box(script))
                    .unwrap_or_else(|error| panic!("execute benchmark script: {error}")),
            )
        });
    });

    let mut module_runtime = runtime();
    let mut loader = NoImports;
    let module = ModuleSource {
        path: Path::new("benchmark-entry.mjs").to_path_buf(),
        source: "export default (() => { let sum = 0; for (let i = 0; i < 1000; i++) sum += i; return sum; })();".to_owned(),
        format: ModuleFormat::Esm,
        named_exports: Vec::new(),
    };
    group.bench_function(
        "module_compile_link_and_execute_1000_iterations",
        |benchmark| {
            benchmark.iter(|| {
                module_runtime
                    .execute_module(black_box(module.clone()), &mut loader)
                    .unwrap_or_else(|error| panic!("execute benchmark module: {error}"));
            });
        },
    );
    group.finish();
}

struct NoImports;

impl ModuleLoader for NoImports {
    fn load(&mut self, _referrer: &Path, specifier: &str) -> Result<ModuleSource, String> {
        Err(format!("unexpected benchmark import: {specifier}"))
    }
}

criterion_group!(benches, runtime_benchmarks);
criterion_main!(benches);
