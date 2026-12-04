#![warn(missing_docs)]

//! Domain types and transactional storage interfaces for PNE's package content store.
//!
//! # Examples
//!
//! ```
//! use cas::address::ContentAddress;
//!
//! let address = ContentAddress::hash(b"package bytes");
//! assert_eq!(address.as_bytes().len(), 32);
//! ```

pub mod address;
pub mod integrity;
pub mod link;
pub mod store;
pub mod transaction;
