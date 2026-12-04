//! Thread-safe task scheduling and polling for runtime work.
//!
//! # Examples
//!
//! Use [`TaskEventLoop::handle`] to schedule work and [`EventLoop::poll`] to execute it.
//!
//! # Errors
//!
//! Scheduling fails if the loop has been dropped, and polling reports task failures.
//!
//! # Panics
//!
//! This module does not intentionally panic. Task panics propagate on the polling thread.

use std::error::Error;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

type Task = Box<dyn FnOnce() -> Result<(), Box<dyn Error + Send + Sync>> + Send + 'static>;

/// Minimal interface for polling one event-loop turn.
///
/// # Examples
///
/// Implement this trait when embedding a custom runtime scheduler.
///
/// # Errors
///
/// Implementations return an error when a queued runtime task fails.
///
/// # Panics
///
/// Implementations should not panic.
pub trait EventLoop {
    /// Executes one non-blocking event-loop turn.
    ///
    /// # Examples
    ///
    /// Call repeatedly until the method returns `Ok(false)`.
    ///
    /// # Errors
    ///
    /// Returns an error when the task selected for this turn fails.
    ///
    /// # Panics
    ///
    /// Implementations should not panic.
    fn poll(&mut self) -> Result<bool, Box<dyn Error + Send + Sync>>;
}

/// A producer handle for submitting one-shot tasks to an event loop.
///
/// # Examples
///
/// Clone a handle to schedule work from another thread.
///
/// # Errors
///
/// [`Self::schedule`] returns [`ScheduleError`] after the loop has been dropped.
///
/// # Panics
///
/// Scheduling does not panic.
#[derive(Clone)]
pub struct EventLoopHandle {
    sender: Sender<Task>,
}

impl EventLoopHandle {
    /// Adds a one-shot task to the event loop queue.
    ///
    /// # Examples
    ///
    /// Schedule a closure that returns `Ok(())` when its work completes.
    ///
    /// # Errors
    ///
    /// Returns [`ScheduleError`] when the receiving event loop no longer exists.
    ///
    /// # Panics
    ///
    /// This method does not panic.
    pub fn schedule<F>(&self, task: F) -> Result<(), ScheduleError>
    where
        F: FnOnce() -> Result<(), Box<dyn Error + Send + Sync>> + Send + 'static,
    {
        self.sender
            .send(Box::new(task))
            .map_err(|_| ScheduleError::LoopDropped)
    }
}

/// A non-blocking event loop that executes one queued task per poll.
///
/// # Examples
///
/// ```
/// use engine_core::event_loop::{EventLoop, TaskEventLoop};
/// let mut event_loop = TaskEventLoop::new();
/// event_loop.handle().schedule(|| Ok(()))?;
/// assert!(event_loop.poll()?);
/// assert!(!event_loop.poll()?);
/// # Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
/// ```
///
/// # Errors
///
/// Polling returns a queued task's error, while scheduling errors are returned by its handle.
///
/// # Panics
///
/// This type does not intentionally panic. A panic in a task propagates from [`Self::poll`].
pub struct TaskEventLoop {
    sender: Sender<Task>,
    receiver: Receiver<Task>,
}

impl TaskEventLoop {
    /// Creates an empty event loop and its initial producer handle.
    ///
    /// # Examples
    ///
    /// Construct a loop before scheduling runtime callbacks.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn new() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self { sender, receiver }
    }

    /// Returns a cloneable handle for scheduling work from any thread.
    ///
    /// # Examples
    ///
    /// Retain the handle in a worker that produces runtime tasks.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn handle(&self) -> EventLoopHandle {
        EventLoopHandle {
            sender: self.sender.clone(),
        }
    }
}

impl Default for TaskEventLoop {
    /// Creates an empty event loop.
    ///
    /// # Examples
    ///
    /// `TaskEventLoop::default()` is equivalent to [`TaskEventLoop::new`].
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

impl EventLoop for TaskEventLoop {
    fn poll(&mut self) -> Result<bool, Box<dyn Error + Send + Sync>> {
        match self.receiver.try_recv() {
            Ok(task) => {
                task()?;
                Ok(true)
            }
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => Ok(false),
        }
    }
}

/// Failure to submit a task to an event loop.
///
/// # Examples
///
/// Match this error when a worker outlives the event loop it targets.
///
/// # Errors
///
/// This type is returned by [`EventLoopHandle::schedule`].
///
/// # Panics
///
/// This type cannot panic.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum ScheduleError {
    /// The event loop was dropped before the task was scheduled.
    #[error("event loop has been dropped")]
    LoopDropped,
}
