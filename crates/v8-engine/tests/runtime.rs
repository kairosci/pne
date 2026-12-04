#![allow(missing_docs)]

use engine_core::runtime::{Runtime, RuntimeBuilder};
use v8_engine::V8Engine;

fn start_engine(heap_limit: Option<usize>) -> Runtime<engine_core::runtime::Running<V8Engine>> {
    let builder = RuntimeBuilder::default().worker_threads(1);
    let builder = match heap_limit {
        Some(limit) => builder.max_heap_bytes(limit),
        None => builder,
    };
    let config = builder
        .build()
        .unwrap_or_else(|error| panic!("runtime config: {error}"));
    let configured = Runtime::new()
        .configure(config)
        .unwrap_or_else(|error| panic!("runtime configure: {error}"));
    configured
        .start(V8Engine::default())
        .unwrap_or_else(|error| panic!("runtime start: {error}"))
}

#[test]
fn evaluates_javascript_and_returns_the_result() {
    let mut runtime = start_engine(None);
    assert_eq!(
        runtime.execute("1 + 2").unwrap_or_else(|e| panic!("{e}")),
        "3"
    );
}

#[test]
fn preserves_globals_between_executions() {
    let mut runtime = start_engine(None);
    assert_eq!(
        runtime
            .execute("globalThis.answer = 42")
            .unwrap_or_else(|e| panic!("{e}")),
        "42"
    );
    assert_eq!(
        runtime.execute("answer").unwrap_or_else(|e| panic!("{e}")),
        "42"
    );
}

#[test]
fn reports_syntax_errors() {
    let mut runtime = start_engine(None);
    assert!(runtime.execute("let =").is_err());
}

#[test]
fn reports_runtime_exceptions() {
    let mut runtime = start_engine(None);
    assert!(runtime.execute("throw new Error('boom')").is_err());
}

#[test]
fn starts_with_a_configured_heap_limit() {
    let mut runtime = start_engine(Some(64 * 1024 * 1024));
    assert_eq!(
        runtime.execute("6 * 7").unwrap_or_else(|e| panic!("{e}")),
        "42"
    );
}
