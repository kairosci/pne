#![allow(missing_docs)]

use engine_core::runtime::{Runtime, RuntimeBuilder};
use v8_engine::V8Engine;

#[test]
fn rejects_a_different_worker_count_after_v8_initialization() {
    let first_config = RuntimeBuilder::default()
        .worker_threads(2)
        .build()
        .unwrap_or_else(|error| panic!("first runtime config: {error}"));
    let first_configured = Runtime::new()
        .configure(first_config)
        .unwrap_or_else(|error| panic!("first runtime configure: {error}"));
    first_configured
        .start(V8Engine::default())
        .unwrap_or_else(|error| panic!("first runtime start: {error}"));

    let second_config = RuntimeBuilder::default()
        .worker_threads(1)
        .build()
        .unwrap_or_else(|error| panic!("second runtime config: {error}"));
    let second_configured = Runtime::new()
        .configure(second_config)
        .unwrap_or_else(|error| panic!("second runtime configure: {error}"));
    let result = second_configured.start(V8Engine::default());

    assert!(result.is_err());
}
