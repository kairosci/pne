//! Criterion benchmarks for cold process startup.
//!
//! # Examples
//!
//! Run with `cargo bench -p cli --bench startup` after building the `pne` binary.
//!
//! # Errors
//!
//! A benchmark panics if a process cannot start or exits unsuccessfully.
//!
//! # Panics
//!
//! Benchmark execution panics when required executables are unavailable.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use criterion::{Criterion, criterion_group, criterion_main};
use std::hint::black_box;

fn startup(criterion: &mut Criterion) {
    let executable = pne_executable();
    let node = std::env::var_os("NODE").unwrap_or_else(|| "node".into());
    let mut group = criterion.benchmark_group("cold_process_startup");
    group.bench_function("pne_version", |benchmark| {
        benchmark.iter(|| run_successfully(&executable, "--version"));
    });
    group.bench_function("node_version", |benchmark| {
        benchmark.iter(|| run_successfully(&node, "--version"));
    });
    group.finish();
}

fn pne_executable() -> PathBuf {
    if let Some(path) = std::env::var_os("PNE_EXECUTABLE") {
        return PathBuf::from(path);
    }
    if let Some(path) = option_env!("CARGO_BIN_EXE_pne") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return path;
        }
    }
    let executable_name = format!("pne{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .and_then(|current| {
            current
                .ancestors()
                .find(|ancestor| {
                    matches!(
                        ancestor.file_name().and_then(|name| name.to_str()),
                        Some("release" | "debug")
                    ) && ancestor.join(&executable_name).is_file()
                })
                .map(|directory| directory.join(&executable_name))
        })
        .unwrap_or_else(|| PathBuf::from(executable_name))
}

fn run_successfully(program: impl AsRef<std::ffi::OsStr>, argument: &str) {
    let output = Command::new(program.as_ref())
        .arg(argument)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap_or_else(|error| panic!("start process: {error}"));
    assert!(
        output.success(),
        "{} exited with {output}",
        program.as_ref().to_string_lossy()
    );
    black_box(output.code());
}

criterion_group!(benches, startup);
criterion_main!(benches);
