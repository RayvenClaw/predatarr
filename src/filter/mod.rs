//! Stage 5 of the indexer proxy: drop releases an instance would reject anyway
//! (docs/specs/release-filter.md). Every check answers yes, no or unknown, and only a sure "no"
//! removes a release.

pub mod diag;
pub mod facts;
pub mod formats;
pub mod judge;
pub mod language;
pub mod pattern;
pub mod quality;

pub mod service;

pub use service::{Filter, changed, instance_changed, items_changed};
