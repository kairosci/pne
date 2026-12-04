#![warn(missing_docs)]

//! Self-extracting application payloads for PNE.
//!
//! [`format`](mod@format) defines and validates the versioned payload envelope,
//! [`builder`](mod@builder) collects an application tree and appends it to a copy
//! of the PNE executable, and [`bootstrap`](mod@bootstrap) detects and extracts
//! an embedded payload at startup.

pub mod bootstrap;
pub mod builder;
pub mod format;

pub use format::{Entry, Payload, PayloadError, PayloadFile};
