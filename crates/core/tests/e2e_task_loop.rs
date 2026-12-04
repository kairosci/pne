//! End-to-end scheduling and polling tests for the runtime task loop.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use engine_core::event_loop::{EventLoop, TaskEventLoop};
use engine_core::runtime::RuntimeBuilder;

#[test]
fn runtime_builder_uses_system_worker_count_and_no_artificial_heap_limit() {
    let runtime = RuntimeBuilder::default()
        .build()
        .unwrap_or_else(|error| panic!("build runtime configuration: {error}"));

    let system_workers = std::thread::available_parallelism()
        .unwrap_or_else(|error| panic!("discover available worker count: {error}"));

    assert_eq!(runtime.worker_threads(), system_workers.get());
    assert_eq!(runtime.max_heap_bytes(), None);
}

#[test]
fn polls_scheduled_tasks_one_at_a_time_until_the_queue_is_empty() {
    let mut event_loop = TaskEventLoop::new();
    let handle = event_loop.handle();
    let completed = Arc::new(AtomicUsize::new(0));
    let worker_completed = Arc::clone(&completed);
    let worker = thread::spawn(move || {
        handle
            .schedule(move || {
                worker_completed.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
            .unwrap_or_else(|error| panic!("schedule first task: {error}"));
    });
    worker
        .join()
        .unwrap_or_else(|_| panic!("task producer thread panicked"));
    let second_completed = Arc::clone(&completed);
    event_loop
        .handle()
        .schedule(move || {
            second_completed.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap_or_else(|error| panic!("schedule second task: {error}"));
    assert!(
        event_loop
            .poll()
            .unwrap_or_else(|error| panic!("poll: {error}"))
    );
    assert_eq!(completed.load(Ordering::SeqCst), 1);
    assert!(
        event_loop
            .poll()
            .unwrap_or_else(|error| panic!("poll: {error}"))
    );
    assert_eq!(completed.load(Ordering::SeqCst), 2);
    assert!(
        !event_loop
            .poll()
            .unwrap_or_else(|error| panic!("poll: {error}"))
    );
}

#[test]
fn reports_a_task_error_and_continues_with_later_tasks() {
    let mut event_loop = TaskEventLoop::new();
    let handle = event_loop.handle();
    handle
        .schedule(|| Err(Box::new(io::Error::other("task failed"))))
        .unwrap_or_else(|error| panic!("schedule failing task: {error}"));
    let completed = Arc::new(AtomicUsize::new(0));
    let later_completed = Arc::clone(&completed);
    handle
        .schedule(move || {
            later_completed.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap_or_else(|error| panic!("schedule later task: {error}"));
    let failure = event_loop
        .poll()
        .err()
        .unwrap_or_else(|| panic!("failing task should report an error"));
    assert_eq!(failure.to_string(), "task failed");
    assert!(
        event_loop
            .poll()
            .unwrap_or_else(|error| panic!("poll: {error}"))
    );
    assert_eq!(completed.load(Ordering::SeqCst), 1);
}
