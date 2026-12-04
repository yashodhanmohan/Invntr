#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! LifeCraft document model (L0): sequence records, features and GenBank locations.
//!
//! Coordinates are 0-based and half-open everywhere in the model; GenBank text is 1-based
//! inclusive and is converted at the edge (`Location::parse`, `Location::to_genbank`).

mod core_error;
pub mod edit;
mod feature;
mod location;
mod record;

pub use core_error::CoreError;
pub use feature::{Feature, Qualifier};
pub use location::{Location, LocationOp, MAX_LOCATION_DEPTH, Span, Strand};
pub use record::{Header, Record, Topology};
