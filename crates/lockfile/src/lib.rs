#![warn(missing_docs)]

//! Validated package metadata and dependency graph interfaces for PNE.
//!
//! # Examples
//!
//! ```
//! use lockfile::package::PackageName;
//!
//! let name = match PackageName::parse("@pnpm/core") {
//!     Ok(name) => name,
//!     Err(error) => panic!("valid package name rejected: {error}"),
//! };
//! assert_eq!(name.as_str(), "@pnpm/core");
//! ```

pub mod graph;
pub mod package;
