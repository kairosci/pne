#![warn(missing_docs)]

//! Runtime lifecycle, isolate abstraction, event loop, and module graph interfaces for PNE.
//!
//! The crate keeps engine policy behind Rust traits so lifecycle and resolution behavior
//! can be tested independently from a particular JavaScript engine.
//!
//! # Examples
//!
//! ```
//! use engine_core::runtime::RuntimeBuilder;
//!
//! let runtime = RuntimeBuilder::default();
//! assert!(runtime.is_configured());
//! ```

pub mod event_loop;
pub mod module_graph;
pub mod runtime;
