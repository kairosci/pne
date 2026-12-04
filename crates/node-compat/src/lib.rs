#![warn(missing_docs)]

//! Rust-native modules implementing the Node.js compatibility surface used by PNE.
//!
//! # Examples
//!
//! ```
//! use node_compat::path::join;
//! assert_eq!(join(["node_modules", "pkg"]), "node_modules/pkg");
//! ```

pub mod crypto;
pub mod fetcher;
pub mod fs;
pub mod os;
pub mod path;
pub mod process;
pub mod url;
