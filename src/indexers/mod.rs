//! The indexer proxy (docs/specs/indexer-proxy.md): Newznab/Torznab queries from the *arr are
//! validated, answered from a cache or fetched from the real indexer, and re-emitted.

pub mod params;
pub mod service;
pub mod upstream;
pub mod xml;

pub use service::{Indexers, Origin, ProxyError};
